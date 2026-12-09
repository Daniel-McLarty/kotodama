// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use serde::Deserialize;

use crate::models::{
    CtcLogitsMatrix, PhonemeModelDownloadProgress, PhonemeModelSpec, PhonemeModelStatus,
};
use crate::mora::PhonemeCtcBackend;

const DEFAULT_PHONEME_MODEL_ID: &str = "air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX";
const DEFAULT_PHONEME_MODEL_BASE_URL: &str =
    "https://huggingface.co/air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX/resolve/main";
const DEFAULT_PHONEME_MODEL_CACHE_DIR_NAME: &str = "japanese-hubert-base-phoneme-ctc-v4";
const MODEL_ONNX_FILENAME: &str = "model_q4.onnx";
const MODEL_VOCAB_FILENAME: &str = "vocab.json";
const MODEL_PREPROCESSOR_FILENAME: &str = "preprocessor_config.json";

const REMOTE_MODEL_FILES: [(&str, &str); 3] = [
    ("preprocessor_config.json", MODEL_PREPROCESSOR_FILENAME),
    ("vocab.json", MODEL_VOCAB_FILENAME),
    ("onnx/model_q4.onnx", MODEL_ONNX_FILENAME),
];

const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;

/// Returns metadata describing Kotodama's default local Japanese phoneme CTC model.
pub fn default_model_spec() -> PhonemeModelSpec {
    PhonemeModelSpec {
        model_id: DEFAULT_PHONEME_MODEL_ID.to_string(),
        display_name: "Japanese HuBERT Phoneme CTC (q4 ONNX)".to_string(),
        license: "Apache-2.0".to_string(),
        expected_size_mb: 63,
    }
}

/// Resolves the cache subdirectory for the default Japanese phoneme model inside `models_root`.
pub fn default_model_cache_dir(models_root: &Path) -> PathBuf {
    models_root.join(DEFAULT_PHONEME_MODEL_CACHE_DIR_NAME)
}

/// Thread-safe progress and cancellation handle shared with an in-flight model download.
#[derive(Debug, Clone)]
pub struct ModelDownloadHandle {
    progress: Arc<Mutex<PhonemeModelDownloadProgress>>,
    cancelled: Arc<AtomicBool>,
}

impl Default for ModelDownloadHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelDownloadHandle {
    /// Creates a new [`ModelDownloadHandle`] initialized to zero progress.
    pub fn new() -> Self {
        Self {
            progress: Arc::new(Mutex::new(PhonemeModelDownloadProgress {
                bytes_downloaded: 0,
                total_bytes: None,
                current_file: String::new(),
                completed_files: 0,
                total_files: REMOTE_MODEL_FILES.len(),
            })),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns a point-in-time snapshot of download progress.
    pub fn snapshot(&self) -> PhonemeModelDownloadProgress {
        match self.progress.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Signals the active download worker to abort cleanly and clean up temporary files.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Returns `true` if cancellation was requested for this download handle.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn update(&self, update_fn: impl FnOnce(&mut PhonemeModelDownloadProgress)) {
        match self.progress.lock() {
            Ok(mut guard) => update_fn(&mut guard),
            Err(poisoned) => update_fn(&mut poisoned.into_inner()),
        }
    }
}

/// Recoverable error returned when downloading the local phoneme CTC model fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDownloadFailure {
    /// Human-readable description of the download or verification failure.
    pub message: String,
    /// Whether the failure indicates an offline, DNS, or unreachable network condition.
    pub is_offline: bool,
}

impl fmt::Display for ModelDownloadFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ModelDownloadFailure {}

#[derive(Debug, Deserialize)]
struct PreprocessorConfig {
    #[serde(default)]
    do_normalize: bool,
}

fn model_cache_paths(cache_dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    (
        cache_dir.join(MODEL_ONNX_FILENAME),
        cache_dir.join(MODEL_VOCAB_FILENAME),
        cache_dir.join(MODEL_PREPROCESSOR_FILENAME),
    )
}

/// Inspects `cache_dir` and returns [`PhonemeModelStatus::Ready`] when all model assets are valid.
pub fn inspect_cached_model(cache_dir: &Path) -> PhonemeModelStatus {
    let (onnx_path, vocab_path, preproc_path) = model_cache_paths(cache_dir);

    let mut total_bytes = 0_u64;
    for path in [&onnx_path, &vocab_path, &preproc_path] {
        let Ok(meta) = fs::metadata(path) else {
            return PhonemeModelStatus::NotDownloaded;
        };
        if !meta.is_file() || meta.len() == 0 {
            return PhonemeModelStatus::NotDownloaded;
        }
        total_bytes = total_bytes.saturating_add(meta.len());
    }

    if load_vocab_from_file(&vocab_path).is_err() || load_do_normalize(&preproc_path).is_err() {
        return PhonemeModelStatus::NotDownloaded;
    }

    PhonemeModelStatus::Ready {
        model_id: DEFAULT_PHONEME_MODEL_ID.to_string(),
        cache_dir: cache_dir.to_path_buf(),
        size_bytes: total_bytes,
    }
}

/// Downloads the default Japanese phoneme ONNX model from Hugging Face into `cache_dir`.
pub fn download_default_model(
    cache_dir: &Path,
    handle: Option<&ModelDownloadHandle>,
) -> std::result::Result<PhonemeModelStatus, ModelDownloadFailure> {
    download_model_from_base_url(DEFAULT_PHONEME_MODEL_BASE_URL, cache_dir, handle)
}

/// Streams required phoneme model files from `base_url` into `cache_dir` using atomic `.part` writes.
pub fn download_model_from_base_url(
    base_url: &str,
    cache_dir: &Path,
    handle: Option<&ModelDownloadHandle>,
) -> std::result::Result<PhonemeModelStatus, ModelDownloadFailure> {
    download_model_with_callback(base_url, cache_dir, handle, None)
}

pub(crate) fn download_default_with_callback(
    cache_dir: &Path,
    mut on_progress: impl FnMut(PhonemeModelDownloadProgress),
) -> std::result::Result<PhonemeModelStatus, ModelDownloadFailure> {
    download_model_with_callback(
        DEFAULT_PHONEME_MODEL_BASE_URL,
        cache_dir,
        None,
        Some(&mut on_progress),
    )
}

fn download_model_with_callback(
    base_url: &str,
    cache_dir: &Path,
    handle: Option<&ModelDownloadHandle>,
    mut on_progress: Option<&mut dyn FnMut(PhonemeModelDownloadProgress)>,
) -> std::result::Result<PhonemeModelStatus, ModelDownloadFailure> {
    let trimmed_base = base_url.trim().trim_end_matches('/');
    if trimmed_base.is_empty() {
        return Err(ModelDownloadFailure {
            message: "Model download base URL cannot be empty.".to_string(),
            is_offline: false,
        });
    }

    fs::create_dir_all(cache_dir).map_err(|err| ModelDownloadFailure {
        message: format!(
            "Could not create phoneme model cache directory at {}: {err}",
            cache_dir.display()
        ),
        is_offline: false,
    })?;

    let agent = build_download_agent();
    let mut cumulative_downloaded = 0_u64;
    let mut expected_total_bytes = 0_u64;
    let mut all_have_lengths = true;
    let mut snapshot = PhonemeModelDownloadProgress {
        total_files: REMOTE_MODEL_FILES.len(),
        ..PhonemeModelDownloadProgress::default()
    };

    let emit_progress = |current: &PhonemeModelDownloadProgress,
                         handle: Option<&ModelDownloadHandle>,
                         callback: &mut Option<&mut dyn FnMut(PhonemeModelDownloadProgress)>| {
        if let Some(progress_handle) = handle {
            let next = current.clone();
            progress_handle.update(|p| *p = next);
        }
        if let Some(cb) = callback.as_deref_mut() {
            cb(current.clone());
        }
    };

    for (file_idx, (remote_rel_path, local_filename)) in REMOTE_MODEL_FILES.iter().enumerate() {
        if handle.is_some_and(ModelDownloadHandle::is_cancelled) {
            cleanup_part_files(cache_dir);
            return Err(ModelDownloadFailure {
                message: "Phoneme model download was cancelled.".to_string(),
                is_offline: false,
            });
        }

        let url = format!("{trimmed_base}/{remote_rel_path}");
        let dest_path = cache_dir.join(local_filename);
        let part_path = cache_dir.join(format!("{local_filename}.part"));

        snapshot.current_file = (*local_filename).to_string();
        snapshot.completed_files = file_idx;
        snapshot.total_files = REMOTE_MODEL_FILES.len();
        emit_progress(&snapshot, handle, &mut on_progress);

        let response = agent.get(&url).call().map_err(|err| {
            cleanup_part_files(cache_dir);
            classify_download_error(&url, &err)
        })?;

        let content_length = response
            .headers()
            .get("content-length")
            .and_then(|val| val.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());

        match content_length {
            Some(len) if all_have_lengths => {
                expected_total_bytes = expected_total_bytes.saturating_add(len);
            }
            _ => {
                all_have_lengths = false;
            }
        }

        snapshot.total_bytes = if all_have_lengths && expected_total_bytes > 0 {
            Some(expected_total_bytes)
        } else {
            content_length.map(|len| cumulative_downloaded.saturating_add(len))
        };
        emit_progress(&snapshot, handle, &mut on_progress);

        let mut reader = response.into_body().into_reader();
        let mut part_file = File::create(&part_path).map_err(|err| {
            cleanup_part_files(cache_dir);
            ModelDownloadFailure {
                message: format!(
                    "Failed to create temporary model file {}: {err}",
                    part_path.display()
                ),
                is_offline: false,
            }
        })?;

        let mut buf = vec![0_u8; DOWNLOAD_CHUNK_BYTES];
        let mut file_bytes = 0_u64;
        loop {
            if handle.is_some_and(ModelDownloadHandle::is_cancelled) {
                drop(part_file);
                cleanup_part_files(cache_dir);
                return Err(ModelDownloadFailure {
                    message: "Phoneme model download was cancelled.".to_string(),
                    is_offline: false,
                });
            }

            let bytes_read = reader.read(&mut buf).map_err(|err| {
                let offline = is_offline_io_error(&err);
                cleanup_part_files(cache_dir);
                ModelDownloadFailure {
                    message: if offline {
                        format!(
                            "Lost internet connection while downloading {local_filename}: {err}"
                        )
                    } else {
                        format!("Failed reading {local_filename} from {url}: {err}")
                    },
                    is_offline: offline,
                }
            })?;

            if bytes_read == 0 {
                break;
            }

            part_file.write_all(&buf[..bytes_read]).map_err(|err| {
                cleanup_part_files(cache_dir);
                ModelDownloadFailure {
                    message: format!(
                        "Failed writing {local_filename} to {}: {err}",
                        part_path.display()
                    ),
                    is_offline: false,
                }
            })?;

            let chunk_u64 = bytes_read as u64;
            file_bytes = file_bytes.saturating_add(chunk_u64);
            cumulative_downloaded = cumulative_downloaded.saturating_add(chunk_u64);

            snapshot.bytes_downloaded = cumulative_downloaded;
            emit_progress(&snapshot, handle, &mut on_progress);
        }

        part_file.flush().map_err(|err| {
            cleanup_part_files(cache_dir);
            ModelDownloadFailure {
                message: format!("Failed flushing {local_filename} to disk: {err}"),
                is_offline: false,
            }
        })?;
        drop(part_file);

        if file_bytes == 0 {
            cleanup_part_files(cache_dir);
            return Err(ModelDownloadFailure {
                message: format!("Downloaded {local_filename} was empty (0 bytes)."),
                is_offline: false,
            });
        }

        if let Some(expected_len) = content_length
            && file_bytes != expected_len
        {
            cleanup_part_files(cache_dir);
            return Err(ModelDownloadFailure {
                message: format!(
                    "Incomplete download for {local_filename}: received {file_bytes} of {expected_len} bytes."
                ),
                is_offline: true,
            });
        }

        if dest_path.exists() {
            let _ = fs::remove_file(&dest_path);
        }
        fs::rename(&part_path, &dest_path).map_err(|err| {
            cleanup_part_files(cache_dir);
            ModelDownloadFailure {
                message: format!(
                    "Failed to finalize model file {}: {err}",
                    dest_path.display()
                ),
                is_offline: false,
            }
        })?;

        snapshot.completed_files = file_idx + 1;
        emit_progress(&snapshot, handle, &mut on_progress);
    }

    let status = inspect_cached_model(cache_dir);
    if !status.is_ready() {
        return Err(ModelDownloadFailure {
            message: "Downloaded model files failed vocabulary or config validation.".to_string(),
            is_offline: false,
        });
    }
    Ok(status)
}

/// Removes cached phoneme model files inside `cache_dir` so a clean re-download can run.
pub fn delete_cached_model(cache_dir: &Path) -> Result<()> {
    cleanup_part_files(cache_dir);
    for (_, local_filename) in REMOTE_MODEL_FILES {
        let path = cache_dir.join(local_filename);
        if path.exists() {
            fs::remove_file(&path).with_context(|| {
                format!("Failed to remove cached model file {}", path.display())
            })?;
        }
    }
    Ok(())
}

fn is_offline_ureq_error(err: &ureq::Error) -> bool {
    match err {
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) => true,
        ureq::Error::Io(io_err) => is_offline_io_error(io_err),
        _ => false,
    }
}

/// Local ONNX Runtime inference backend for Japanese HuBERT phoneme CTC scoring.
pub struct OrtPhonemeCtcBackend {
    session: Mutex<Session>,
    vocab: Vec<String>,
    blank_id: usize,
    do_normalize: bool,
    input_name: String,
}

impl fmt::Debug for OrtPhonemeCtcBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrtPhonemeCtcBackend")
            .field("vocab_len", &self.vocab.len())
            .field("blank_id", &self.blank_id)
            .field("do_normalize", &self.do_normalize)
            .field("input_name", &self.input_name)
            .finish_non_exhaustive()
    }
}

impl OrtPhonemeCtcBackend {
    /// Loads the cached ONNX graph, `vocab.json`, and `preprocessor_config.json` from `cache_dir`.
    pub fn load_from_dir(cache_dir: &Path) -> Result<Self> {
        let (onnx_path, vocab_path, preproc_path) = model_cache_paths(cache_dir);

        if !onnx_path.is_file() {
            bail!(
                "Missing ONNX phoneme model weights at {}",
                onnx_path.display()
            );
        }

        let (vocab, blank_id) = load_vocab_from_file(&vocab_path)?;
        let do_normalize = load_do_normalize(&preproc_path)?;

        let env = shared_ort_environment()?;

        let session = Session::builder(&env)
            .map_err(|err| anyhow::anyhow!("Failed to create ONNX Runtime session builder: {err}"))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|err| anyhow::anyhow!("Failed to set ONNX graph optimization level: {err}"))?
            .with_intra_threads(2)
            .map_err(|err| anyhow::anyhow!("Failed to set ONNX intra-op thread count: {err}"))?
            .commit_from_file(&onnx_path)
            .map_err(|err| {
                anyhow::anyhow!(
                    "Failed to load ONNX phoneme model {}: {err}",
                    onnx_path.display()
                )
            })?;

        let input_name = session
            .inputs()
            .iter()
            .find(|outlet| outlet.name() == "input_values")
            .or_else(|| session.inputs().first())
            .map(|outlet| outlet.name().to_string())
            .unwrap_or_else(|| "input_values".to_string());

        Ok(Self {
            session: Mutex::new(session),
            vocab,
            blank_id,
            do_normalize,
            input_name,
        })
    }
}

impl PhonemeCtcBackend for OrtPhonemeCtcBackend {
    fn name(&self) -> &'static str {
        "japanese-hubert-phoneme-ctc-v4-onnx"
    }

    fn infer_logits(&self, mono_16khz: &[f32]) -> Result<CtcLogitsMatrix> {
        if mono_16khz.is_empty() {
            bail!("Cannot run phoneme CTC inference on an empty audio buffer");
        }

        let prepared = if self.do_normalize {
            zero_mean_unit_variance(mono_16khz)
        } else {
            mono_16khz.to_vec()
        };

        let sample_len = prepared.len();
        let input_tensor = Tensor::from_array(([1_usize, sample_len], prepared))
            .map_err(|err| anyhow::anyhow!("Failed to build ONNX input audio tensor: {err}"))?;

        let mut session_guard = self.session.lock().map_err(|_| {
            anyhow::anyhow!("ONNX phoneme model session lock was poisoned after an earlier panic")
        })?;

        let inputs = ort::inputs![self.input_name.as_str() => input_tensor];
        let outputs = session_guard
            .run(inputs)
            .map_err(|err| anyhow::anyhow!("ONNX phoneme model inference failed: {err}"))?;

        if outputs.len() == 0 {
            bail!("ONNX phoneme model returned zero output tensors");
        }
        let (shape, raw_logits) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|err| anyhow::anyhow!("Failed to extract ONNX CTC output logits: {err}"))?;

        let dims: Vec<usize> = shape
            .iter()
            .map(|&d| usize::try_from(d).unwrap_or(0))
            .collect();
        if dims.len() != 3 || dims[0] != 1 {
            bail!("Unexpected ONNX CTC output tensor shape: {dims:?}");
        }
        let frames = dims[1];
        let vocab_size = dims[2];
        if vocab_size != self.vocab.len() {
            bail!(
                "ONNX output vocabulary dimension ({vocab_size}) does not match vocab.json ({})",
                self.vocab.len()
            );
        }

        CtcLogitsMatrix::new(
            frames,
            vocab_size,
            raw_logits.to_vec(),
            self.vocab.clone(),
            self.blank_id,
        )
    }
}

static SHARED_ORT_ENV: OnceLock<std::result::Result<Environment, String>> = OnceLock::new();

fn shared_ort_environment() -> Result<Environment> {
    let result = SHARED_ORT_ENV.get_or_init(|| {
        ort::init()
            .with_name("kotodama")
            .build()
            .map_err(|err| format!("Failed to initialize ONNX Runtime environment: {err}"))
    });
    match result {
        Ok(env) => Ok(env.clone()),
        Err(msg) => bail!("{msg}"),
    }
}

fn build_download_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .build();
    config.into()
}

fn classify_download_error(url: &str, err: &ureq::Error) -> ModelDownloadFailure {
    let is_offline = is_offline_ureq_error(err);
    let message = if is_offline {
        format!(
            "Unable to download the Japanese phoneme model because you appear to be offline or Hugging Face is unreachable ({err})."
        )
    } else {
        format!("Download request failed for {url}: {err}")
    };
    ModelDownloadFailure {
        message,
        is_offline,
    }
}

fn is_offline_io_error(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::NotConnected
            | ErrorKind::TimedOut
            | ErrorKind::UnexpectedEof
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::AddrNotAvailable
    ) {
        return true;
    }

    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("failed to lookup address")
        || msg.contains("temporary failure in name resolution")
        || msg.contains("name or service not known")
        || msg.contains("nodename nor servname")
        || msg.contains("no such host")
}

fn cleanup_part_files(cache_dir: &Path) {
    for (_, local_filename) in REMOTE_MODEL_FILES {
        let part_path = cache_dir.join(format!("{local_filename}.part"));
        if part_path.exists() {
            let _ = fs::remove_file(part_path);
        }
    }
}

fn load_vocab_from_file(path: &Path) -> Result<(Vec<String>, usize)> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read phoneme vocabulary at {}", path.display()))?;
    let map: BTreeMap<String, usize> = serde_json::from_str(&raw)
        .with_context(|| format!("Failed to parse phoneme vocabulary JSON at {}", path.display()))?;

    if map.is_empty() {
        bail!("Phoneme vocabulary at {} is empty", path.display());
    }
    let blank_id = map.get("PAD").copied().unwrap_or(0);
    let max_id = map.values().copied().max().unwrap_or(0);
    let vocab_size = max_id.saturating_add(1);
    let mut vocab = vec![String::new(); vocab_size];
    for (token, id) in map {
        if id >= vocab.len() {
            bail!("Vocabulary ID {id} out of range in {}", path.display());
        }
        vocab[id] = token;
    }
    if vocab.iter().any(String::is_empty) {
        bail!("Phoneme vocabulary at {} contains missing token indices", path.display());
    }
    Ok((vocab, blank_id))
}

fn load_do_normalize(path: &Path) -> Result<bool> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read preprocessor config at {}", path.display()))?;
    let parsed: PreprocessorConfig = serde_json::from_str(&raw).with_context(|| {
        format!(
            "Failed to parse preprocessor config JSON at {}",
            path.display()
        )
    })?;
    Ok(parsed.do_normalize)
}

fn zero_mean_unit_variance(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mean = samples.iter().map(|&s| f64::from(s)).sum::<f64>() / samples.len() as f64;
    let var = samples
        .iter()
        .map(|&s| {
            let diff = f64::from(s) - mean;
            diff * diff
        })
        .sum::<f64>()
        / samples.len() as f64;
    let denom = (var + 1e-7).sqrt();
    samples
        .iter()
        .map(|&s| ((f64::from(s) - mean) / denom) as f32)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::thread;
    use std::time::Instant;

    use super::*;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    struct MockHttpServer {
        base_url: String,
        shutdown: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockHttpServer {
        fn shutdown(mut self) {
            self.stop_and_join();
        }

        fn stop_and_join(&mut self) {
            self.shutdown.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    impl Drop for MockHttpServer {
        fn drop(&mut self) {
            self.stop_and_join();
        }
    }

    fn temp_cache_dir(label: &str) -> PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "kotodama_model_mgr_{label}_{}_{}",
            std::process::id(),
            id
        ))
    }

    fn sample_vocab_json() -> String {
        r#"{"PAD":0,"UNK":1,"SOS":2,"EOS":3,"a":4,"i":5,"u":6,"e":7,"o":8,"N":28}"#.replace(
            "28",
            "9",
        )
    }

    fn sample_preproc_json() -> &'static str {
        r#"{"do_normalize":false,"sampling_rate":16000}"#
    }

    fn spawn_mock_http_server(
        routes: BTreeMap<String, (Vec<u8>, Option<usize>)>,
        delay_per_chunk_ms: u64,
    ) -> MockHttpServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback test port");
        listener
            .set_nonblocking(true)
            .expect("set loopback listener nonblocking");
        let addr = listener.local_addr().expect("read loopback addr");
        let expected_requests = routes.len();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_flag = Arc::clone(&shutdown);

        let handle = thread::spawn(move || {
            let mut handled = 0_usize;
            while handled < expected_requests && !shutdown_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        handled += 1;
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

                        let mut req_buf = [0_u8; 2048];
                        let n = stream.read(&mut req_buf).unwrap_or(0);
                        let req_text = String::from_utf8_lossy(&req_buf[..n]);
                        let req_path = req_text
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");

                        if let Some((body, advertised_len)) = routes.get(req_path) {
                            let header_len = advertised_len.unwrap_or(body.len());
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {header_len}\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(header.as_bytes());
                            for chunk in body.chunks(1024) {
                                if shutdown_flag.load(Ordering::Relaxed) {
                                    break;
                                }
                                if delay_per_chunk_ms > 0 {
                                    thread::sleep(Duration::from_millis(delay_per_chunk_ms));
                                }
                                if stream.write_all(chunk).is_err() {
                                    break;
                                }
                            }
                        } else {
                            let _ = stream.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });

        MockHttpServer {
            base_url: format!("http://{addr}"),
            shutdown,
            handle: Some(handle),
        }
    }

    #[test]
    fn inspect_cached_model_validates_missing_partial_corrupt_and_ready_caches() -> Result<()> {
        let dir = temp_cache_dir("inspect");
        assert_eq!(inspect_cached_model(&dir), PhonemeModelStatus::NotDownloaded);

        fs::create_dir_all(&dir)?;
        fs::write(dir.join(MODEL_ONNX_FILENAME), b"fake-onnx")?;
        fs::write(dir.join(MODEL_PREPROCESSOR_FILENAME), sample_preproc_json())?;
        assert_eq!(inspect_cached_model(&dir), PhonemeModelStatus::NotDownloaded);

        fs::write(dir.join(MODEL_VOCAB_FILENAME), "{corrupt")?;
        assert_eq!(inspect_cached_model(&dir), PhonemeModelStatus::NotDownloaded);

        fs::write(dir.join(MODEL_VOCAB_FILENAME), sample_vocab_json())?;
        let status = inspect_cached_model(&dir);
        assert!(status.is_ready());
        if let PhonemeModelStatus::Ready { size_bytes, .. } = status {
            assert!(size_bytes > 20);
        }

        delete_cached_model(&dir)?;
        assert_eq!(inspect_cached_model(&dir), PhonemeModelStatus::NotDownloaded);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn download_model_from_local_server_streams_progress_and_cleans_parts() -> Result<()> {
        let dir = temp_cache_dir("download_ok");
        let onnx_bytes = vec![0x42_u8; 8192];
        let routes = BTreeMap::from([
            (
                "/preprocessor_config.json".to_string(),
                (sample_preproc_json().as_bytes().to_vec(), None),
            ),
            (
                "/vocab.json".to_string(),
                (sample_vocab_json().as_bytes().to_vec(), None),
            ),
            ("/onnx/model_q4.onnx".to_string(), (onnx_bytes.clone(), None)),
        ]);
        let server = spawn_mock_http_server(routes, 0);
        let handle = ModelDownloadHandle::new();

        let status = download_model_from_base_url(&server.base_url, &dir, Some(&handle))
            .expect("local mock server download should succeed");
        server.shutdown();

        assert!(status.is_ready());
        let snap = handle.snapshot();
        assert_eq!(snap.completed_files, 3);
        assert_eq!(snap.total_files, 3);
        assert!(snap.bytes_downloaded >= onnx_bytes.len() as u64);
        assert!(!dir.join("model_q4.onnx.part").exists());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn download_model_supports_cancellation_and_rejects_truncated_and_offline_endpoints() -> Result<()> {
        let cancel_dir = temp_cache_dir("cancel");
        let large_bytes = vec![0x55_u8; 64 * 1024];
        let routes = BTreeMap::from([
            (
                "/preprocessor_config.json".to_string(),
                (sample_preproc_json().as_bytes().to_vec(), None),
            ),
            (
                "/vocab.json".to_string(),
                (sample_vocab_json().as_bytes().to_vec(), None),
            ),
            ("/onnx/model_q4.onnx".to_string(), (large_bytes, None)),
        ]);
        let server = spawn_mock_http_server(routes, 5);
        let handle = ModelDownloadHandle::new();
        let cancel_clone = handle.clone();
        let cancel_thread = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                if cancel_clone.snapshot().current_file == MODEL_ONNX_FILENAME {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            cancel_clone.cancel();
        });
        let cancelled_err =
            download_model_from_base_url(&server.base_url, &cancel_dir, Some(&handle))
                .expect_err("cancelled download should error cleanly");
        let _ = cancel_thread.join();
        server.shutdown();
        assert!(!cancelled_err.is_offline);
        assert!(cancelled_err.message.contains("cancelled"));
        assert!(!cancel_dir.join("model_q4.onnx.part").exists());
        let _ = fs::remove_dir_all(&cancel_dir);

        let trunc_dir = temp_cache_dir("truncated");
        let trunc_routes = BTreeMap::from([
            (
                "/preprocessor_config.json".to_string(),
                (sample_preproc_json().as_bytes().to_vec(), None),
            ),
            (
                "/vocab.json".to_string(),
                (sample_vocab_json().as_bytes().to_vec(), None),
            ),
            (
                "/onnx/model_q4.onnx".to_string(),
                (vec![1_u8; 100], Some(5000)),
            ),
        ]);
        let trunc_server = spawn_mock_http_server(trunc_routes, 0);
        let trunc_err = download_model_from_base_url(&trunc_server.base_url, &trunc_dir, None)
            .expect_err("truncated response should fail");
        trunc_server.shutdown();
        assert!(trunc_err.is_offline);
        assert!(!trunc_dir.join("model_q4.onnx").exists());
        let _ = fs::remove_dir_all(&trunc_dir);

        let offline_listener = TcpListener::bind("127.0.0.1:0")?;
        let closed_port = offline_listener.local_addr()?.port();
        drop(offline_listener);
        let offline_dir = temp_cache_dir("offline");
        let offline_err = download_model_from_base_url(
            &format!("http://127.0.0.1:{closed_port}"),
            &offline_dir,
            None,
        )
        .expect_err("closed port should report offline/unreachable error");
        assert!(offline_err.is_offline);
        assert!(offline_err.message.contains("offline"));
        let _ = fs::remove_dir_all(&offline_dir);

        let dns_err = ureq::Error::Io(std::io::Error::other(
            "failed to lookup address information: Temporary failure in name resolution",
        ));
        assert!(is_offline_ureq_error(&dns_err));

        let spec = default_model_spec();
        assert_eq!(spec.license, "Apache-2.0");
        assert_eq!(
            default_model_cache_dir(Path::new("/tmp/models")),
            PathBuf::from("/tmp/models").join(DEFAULT_PHONEME_MODEL_CACHE_DIR_NAME)
        );
        Ok(())
    }
}
