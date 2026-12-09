// SPDX-License-Identifier: MPL-2.0

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use anyhow::{Context, Result};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Serialize;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use kotodama_core::models::{
    DEFAULT_PAIRING_TOKEN_TTL_SECS, LanSyncServerStatus, PairRequest, PairResponse,
    PairedDevice, PairingQrPayload, ReviewSyncRequest, ReviewSyncResponse, SYNC_PROTOCOL_VERSION,
    SyncManifest,
};
use kotodama_core::scoring::fsrs_bridge::FsrsScheduler;
use kotodama_core::storage::db::KotodamaDb;
use kotodama_core::sync::auth::{
    PairingTokenManager, generate_secret_token, hash_token, is_valid_sha256_hex,
};
use kotodama_core::sync::protocol::{
    build_sync_manifest, content_type_for_audio_filename, default_host_display_name,
    detect_local_lan_ip, process_review_sync, resolve_audio_bytes_by_sha256,
};

use crate::sync::mdns::MdnsAdvertiser;

const MAX_REVIEW_SYNC_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Host-side lifecycle events emitted when a companion device pairs or syncs reviews.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanSyncHostEvent {
    /// A new companion device completed `POST /sync/pair`.
    DevicePaired {
        /// Human-readable companion device name.
        device_name: String,
        /// Companion device UUID.
        device_id: String,
    },
    /// A paired companion device synced reviews via `POST /sync/reviews`.
    ReviewsMerged {
        /// Human-readable companion device name.
        device_name: String,
        /// Number of new review events inserted into Desktop SQLite.
        inserted_reviews: usize,
        /// Number of cards whose FSRS states were deterministically replayed.
        replayed_cards: usize,
    },
}

/// Startup configuration for [`LanSyncServerHandle`].
#[derive(Debug, Clone)]
pub struct LanSyncServerConfig {
    /// Path to Desktop Kotodama's SQLite database.
    pub db_path: PathBuf,
    /// Active deck's `collection.media` directory, if configured.
    pub media_dir: Option<PathBuf>,
    /// Local IP address to bind the HTTP listener on (`0.0.0.0` for LAN access, `127.0.0.1` for tests).
    pub bind_ip: IpAddr,
    /// Preferred TCP port (`0` selects an OS-assigned ephemeral port).
    pub preferred_port: u16,
    /// Human-readable host name advertised in QR codes and manifests.
    pub host_name: String,
    /// Whether to register `_kotodama-sync._tcp.local.` via mDNS.
    pub enable_mdns: bool,
    /// Lifetime in seconds for generated single-use QR pairing tokens.
    pub pairing_ttl_secs: u64,
}

impl LanSyncServerConfig {
    /// Creates a LAN server configuration using default host name and pairing token TTL.
    pub fn for_lan(db_path: PathBuf, media_dir: Option<PathBuf>, preferred_port: u16) -> Self {
        Self {
            db_path,
            media_dir,
            bind_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            preferred_port,
            host_name: default_host_display_name(),
            enable_mdns: true,
            pairing_ttl_secs: DEFAULT_PAIRING_TOKEN_TTL_SECS,
        }
    }
}

#[derive(Clone)]
struct ServerAppState {
    db_path: PathBuf,
    media_dir: Arc<RwLock<Option<PathBuf>>>,
    server_device_id: String,
    host_name: String,
    pairing_manager: Arc<PairingTokenManager>,
    events: Arc<Mutex<Vec<LanSyncHostEvent>>>,
}

/// Handle managing a running embedded Axum LAN sync server and optional mDNS advertisement.
pub struct LanSyncServerHandle {
    bind_addr: SocketAddr,
    advertise_host: String,
    server_device_id: String,
    host_name: String,
    mdns_active: bool,
    mdns_warning: Option<String>,
    pairing_manager: Arc<PairingTokenManager>,
    media_dir: Arc<RwLock<Option<PathBuf>>>,
    events: Arc<Mutex<Vec<LanSyncHostEvent>>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    server_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    mdns: Mutex<Option<MdnsAdvertiser>>,
}

impl fmt::Debug for LanSyncServerHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanSyncServerHandle")
            .field("bind_addr", &self.bind_addr)
            .field("advertise_host", &self.advertise_host)
            .field("mdns_active", &self.mdns_active)
            .finish()
    }
}

impl LanSyncServerHandle {
    /// Starts the embedded HTTP LAN sync server and optional mDNS advertiser in the background.
    pub async fn start(config: LanSyncServerConfig) -> Result<Self> {
        let db_path_for_id = config.db_path.clone();
        let server_device_id = tokio::task::spawn_blocking(move || {
            let db = KotodamaDb::open(&db_path_for_id)?;
            db.device_id()
        })
        .await
        .context("Database device_id task failed")??;

        let listener = match TcpListener::bind((config.bind_ip, config.preferred_port)).await {
            Ok(listener) => listener,
            Err(_) if config.preferred_port != 0 => {
                TcpListener::bind((config.bind_ip, 0))
                    .await
                    .context("Failed to bind LAN sync TCP listener")?
            }
            Err(err) => {
                return Err(err).context("Failed to bind LAN sync TCP listener");
            }
        };

        let bind_addr = listener
            .local_addr()
            .context("Failed to inspect bound LAN sync socket address")?;
        let advertise_ip = if bind_addr.ip().is_unspecified() {
            detect_local_lan_ip()
        } else {
            bind_addr.ip()
        };
        let advertise_host = advertise_ip.to_string();

        let host_name = if config.host_name.trim().is_empty() {
            default_host_display_name()
        } else {
            config.host_name.trim().to_string()
        };

        let (mdns_guard, mdns_active, mdns_warning) = if config.enable_mdns {
            match MdnsAdvertiser::register(
                "kotodama",
                &host_name,
                advertise_ip,
                bind_addr.port(),
                &server_device_id,
                env!("CARGO_PKG_VERSION"),
            ) {
                Ok(adv) => (Some(adv), true, None),
                Err(err) => (
                    None,
                    false,
                    Some(format!("mDNS discovery unavailable ({err:#}); QR pairing still works.")),
                ),
            }
        } else {
            (None, false, None)
        };

        let pairing_manager = Arc::new(PairingTokenManager::new(config.pairing_ttl_secs));
        let media_dir = Arc::new(RwLock::new(config.media_dir));
        let events = Arc::new(Mutex::new(Vec::new()));

        let state = ServerAppState {
            db_path: config.db_path,
            media_dir: Arc::clone(&media_dir),
            server_device_id: server_device_id.clone(),
            host_name: host_name.clone(),
            pairing_manager: Arc::clone(&pairing_manager),
            events: Arc::clone(&events),
        };

        let router = build_router(state);
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let server_task = tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            });
            let _ = server.await;
        });

        Ok(Self {
            bind_addr,
            advertise_host,
            server_device_id,
            host_name,
            mdns_active,
            mdns_warning,
            pairing_manager,
            media_dir,
            events,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            server_task: Mutex::new(Some(server_task)),
            mdns: Mutex::new(mdns_guard),
        })
    }

    /// Issues a fresh single-use QR pairing payload and returns its expiration timestamp.
    pub fn issue_pairing_qr(&self) -> Result<(PairingQrPayload, DateTime<Utc>)> {
        let (token, expires_at) = self.pairing_manager.issue_token(Utc::now())?;
        let payload = PairingQrPayload {
            v: SYNC_PROTOCOL_VERSION,
            host: self.advertise_host.clone(),
            port: self.bind_addr.port(),
            token,
            device_id: self.server_device_id.clone(),
            host_name: self.host_name.clone(),
        };
        payload.validate()?;
        Ok((payload, expires_at))
    }

    /// Invalidates any active unconsumed QR pairing token.
    pub fn invalidate_pairing_token(&self) {
        self.pairing_manager.invalidate();
    }

    /// Updates the `collection.media` directory served by `/sync/audio/{sha256}`.
    pub fn update_media_dir(&self, media_dir: Option<PathBuf>) {
        if let Ok(mut guard) = self.media_dir.write() {
            *guard = media_dir;
        }
    }

    /// Drains any pending host lifecycle events emitted since the previous poll.
    pub fn drain_events(&self) -> Vec<LanSyncHostEvent> {
        let Ok(mut guard) = self.events.lock() else {
            return Vec::new();
        };
        std::mem::take(&mut *guard)
    }

    /// Returns a UI-ready [`LanSyncServerStatus`] snapshot for this running server.
    pub fn status(&self) -> LanSyncServerStatus {
        LanSyncServerStatus::Running {
            advertise_host: self.advertise_host.clone(),
            port: self.bind_addr.port(),
            mdns_active: self.mdns_active,
            mdns_warning: self.mdns_warning.clone(),
        }
    }

    /// Returns the local base URL (`http://host:port`) where this server accepts connections.
    #[cfg(test)]
    pub fn base_url(&self) -> String {
        if self.advertise_host.contains(':') && !self.advertise_host.starts_with('[') {
            format!("http://[{}]:{}", self.advertise_host, self.bind_addr.port())
        } else {
            format!("http://{}:{}", self.advertise_host, self.bind_addr.port())
        }
    }

    /// Gracefully stops the embedded HTTP server and unregisters any active mDNS advertisement.
    pub fn stop(&self) {
        self.pairing_manager.invalidate();
        if let Ok(mut guard) = self.mdns.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.shutdown_tx.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(());
        }
    }

    /// Gracefully stops the embedded HTTP server and waits briefly for active handlers to finish.
    pub async fn stop_and_wait(&self) {
        self.stop();
        let handle = self
            .server_task
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(task) = handle {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
    }
}

impl Drop for LanSyncServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build_router(state: ServerAppState) -> Router {
    Router::new()
        .route("/sync/pair", post(handle_pair))
        .route("/sync/manifest", get(handle_manifest))
        .route("/sync/audio/{sha256}", get(handle_audio))
        .route(
            "/sync/reviews",
            post(handle_reviews).layer(DefaultBodyLimit::max(MAX_REVIEW_SYNC_BODY_BYTES)),
        )
        .with_state(state)
}

#[derive(Debug, Serialize)]
struct ApiErrorBody {
    error: String,
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ApiErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

async fn authenticate_bearer(
    state: &ServerAppState,
    headers: &HeaderMap,
) -> std::result::Result<PairedDevice, ApiError> {
    let raw_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Missing Authorization header"))?;

    let token = raw_header
        .strip_prefix("Bearer ")
        .or_else(|| raw_header.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Invalid Bearer token format"))?;

    let token_hash = hash_token(token);
    let db_path = state.db_path.clone();
    let device = tokio::task::spawn_blocking(move || {
        let db = KotodamaDb::open(&db_path)?;
        db.authenticate_paired_token(&token_hash)
    })
    .await
    .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Auth worker interrupted"))?
    .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")))?;

    device.ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Invalid or revoked bearer token"))
}

async fn handle_pair(
    State(state): State<ServerAppState>,
    Json(payload): Json<PairRequest>,
) -> std::result::Result<Json<PairResponse>, ApiError> {
    let device_id = payload.device_id.trim().to_string();
    let device_name = payload.device_name.trim().to_string();
    if device_id.is_empty() || device_name.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "device_id and device_name are required",
        ));
    }

    state
        .pairing_manager
        .consume_if_valid(&payload.pairing_token, Utc::now())
        .map_err(|err| ApiError::new(StatusCode::UNAUTHORIZED, format!("{err:#}")))?;

    let auth_token = generate_secret_token();
    let token_hash = hash_token(&auth_token);
    let paired_at = Utc::now();
    let db_path = state.db_path.clone();
    let device_id_for_db = device_id.clone();
    let device_name_for_db = device_name.clone();

    tokio::task::spawn_blocking(move || {
        let mut db = KotodamaDb::open(&db_path)?;
        db.upsert_paired_device(&device_id_for_db, &device_name_for_db, &token_hash, paired_at)
    })
    .await
    .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Pairing worker interrupted"))?
    .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")))?;

    if let Ok(mut guard) = state.events.lock() {
        guard.push(LanSyncHostEvent::DevicePaired {
            device_name,
            device_id,
        });
    }

    Ok(Json(PairResponse {
        protocol_version: SYNC_PROTOCOL_VERSION,
        server_device_id: state.server_device_id.clone(),
        host_name: state.host_name.clone(),
        auth_token,
        paired_at,
    }))
}

async fn handle_manifest(
    State(state): State<ServerAppState>,
    headers: HeaderMap,
) -> std::result::Result<Json<SyncManifest>, ApiError> {
    let device = authenticate_bearer(&state, &headers).await?;
    let db_path = state.db_path.clone();
    let media_dir = state.media_dir.read().ok().and_then(|g| g.clone());
    let host_name = state.host_name.clone();
    let device_id = device.device_id;

    let manifest = tokio::task::spawn_blocking(move || {
        let mut db = KotodamaDb::open(&db_path)?;
        let manifest = build_sync_manifest(&db, media_dir.as_deref(), &host_name)?;
        let _ = db.touch_paired_device_sync(&device_id, Utc::now());
        Ok::<_, anyhow::Error>(manifest)
    })
    .await
    .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Manifest worker interrupted"))?
    .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}")))?;

    Ok(Json(manifest))
}

async fn handle_audio(
    State(state): State<ServerAppState>,
    headers: HeaderMap,
    AxumPath(sha256): AxumPath<String>,
) -> std::result::Result<Response, ApiError> {
    let _device = authenticate_bearer(&state, &headers).await?;
    let trimmed = sha256.trim().to_string();
    if !is_valid_sha256_hex(&trimmed) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Audio hash must be a 64-character lowercase SHA-256 hex digest",
        ));
    }

    let db_path = state.db_path.clone();
    let media_dir = state.media_dir.read().ok().and_then(|g| g.clone());
    let sha_lookup = trimmed.clone();

    let resolved = tokio::task::spawn_blocking(move || {
        let db = KotodamaDb::open(&db_path)?;
        resolve_audio_bytes_by_sha256(&db, media_dir.as_deref(), &sha_lookup)
    })
    .await
    .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Audio worker interrupted"))?
    .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, format!("{err:#}")))?;

    let Some((filename, bytes)) = resolved else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Audio clip not found for requested SHA-256 digest",
        ));
    };

    let content_type = content_type_for_audio_filename(&filename);
    let etag = format!("\"{trimmed}\"");
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (header::ETAG, etag),
            (
                header::CACHE_CONTROL,
                "public, max-age=31536000, immutable".to_string(),
            ),
        ],
        bytes,
    )
        .into_response())
}

async fn handle_reviews(
    State(state): State<ServerAppState>,
    headers: HeaderMap,
    Json(payload): Json<ReviewSyncRequest>,
) -> std::result::Result<Json<ReviewSyncResponse>, ApiError> {
    let device = authenticate_bearer(&state, &headers).await?;
    let db_path = state.db_path.clone();
    let device_id = device.device_id.clone();
    let device_name = device.device_name.clone();

    let response = tokio::task::spawn_blocking(move || {
        let mut db = KotodamaDb::open(&db_path)?;
        let scheduler = FsrsScheduler::default_scheduler()?;
        let response = process_review_sync(&mut db, &payload, &scheduler)?;
        db.touch_paired_device_sync(&device_id, Utc::now())?;
        Ok::<_, anyhow::Error>(response)
    })
    .await
    .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Review sync worker interrupted"))?
    .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, format!("{err:#}")))?;

    if let Ok(mut guard) = state.events.lock() {
        guard.push(LanSyncHostEvent::ReviewsMerged {
            device_name,
            inserted_reviews: response.review_merge.inserted_reviews,
            replayed_cards: response.review_merge.replayed_cards,
        });
    }

    Ok(Json(response))
}
