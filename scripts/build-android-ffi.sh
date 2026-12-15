#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ANDROID_DIR="${ROOT_DIR}/mobile/android"
JNILIBS_DIR="${ANDROID_DIR}/app/src/main/jniLibs"
KOTLIN_OUT_DIR="${ANDROID_DIR}/app/src/main/java"

PROFILE="release"
CARGO_PROFILE_FLAG="--release"
if [[ "${1:-}" == "--debug" ]]; then
  PROFILE="debug"
  CARGO_PROFILE_FLAG=""
elif [[ "${1:-}" == "--release" || -z "${1:-}" ]]; then
  PROFILE="release"
  CARGO_PROFILE_FLAG="--release"
else
  echo "Usage: $0 [--debug|--release]" >&2
  exit 1
fi

ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
  if [[ -d "${ANDROID_HOME}/ndk" ]]; then
    ANDROID_NDK_HOME="$(find "${ANDROID_HOME}/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n1)"
  fi
fi
if [[ -z "${ANDROID_NDK_HOME:-}" || ! -d "${ANDROID_NDK_HOME}" ]]; then
  echo "ERROR: ANDROID_NDK_HOME is not set and no NDK was found under ${ANDROID_HOME}/ndk" >&2
  exit 1
fi

HOST_OS="linux-x86_64"
HOST_LIB_EXT="so"
if [[ "$(uname -s)" == "Darwin" ]]; then
  HOST_OS="darwin-x86_64"
  HOST_LIB_EXT="dylib"
fi
TOOLCHAIN_BIN="${ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/${HOST_OS}/bin"
SYSROOT_LIB="${ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/${HOST_OS}/sysroot/usr/lib"

ABIS="${KOTODAMA_ANDROID_ABIS:-arm64-v8a x86_64}"
API_LEVEL=26

mkdir -p "${JNILIBS_DIR}" "${KOTLIN_OUT_DIR}"

for ABI in ${ABIS}; do
  case "${ABI}" in
    arm64-v8a)
      TARGET="aarch64-linux-android"
      CLANG_PREFIX="aarch64-linux-android${API_LEVEL}"
      ENV_SUFFIX="aarch64_linux_android"
      LINKER_ENV="CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"
      ;;
    x86_64)
      TARGET="x86_64-linux-android"
      CLANG_PREFIX="x86_64-linux-android${API_LEVEL}"
      ENV_SUFFIX="x86_64_linux_android"
      LINKER_ENV="CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER"
      ;;
    *)
      echo "Unsupported Android ABI: ${ABI} (supported: arm64-v8a, x86_64)" >&2
      exit 1
      ;;
  esac

  echo "==> Building kotodama-ffi (${PROFILE}) for ${ABI} (${TARGET})..."
  if command -v cargo-ndk >/dev/null 2>&1; then
    (
      cd "${ROOT_DIR}"
      ANDROID_NDK_HOME="${ANDROID_NDK_HOME}" \
        cargo ndk -t "${ABI}" --platform "${API_LEVEL}" -o "${JNILIBS_DIR}" \
        build -p kotodama-ffi --lib ${CARGO_PROFILE_FLAG}
    )
  else
    (
      cd "${ROOT_DIR}"
      export "CC_${ENV_SUFFIX}=${TOOLCHAIN_BIN}/${CLANG_PREFIX}-clang"
      export "CXX_${ENV_SUFFIX}=${TOOLCHAIN_BIN}/${CLANG_PREFIX}-clang++"
      export "AR_${ENV_SUFFIX}=${TOOLCHAIN_BIN}/llvm-ar"
      export "${LINKER_ENV}=${TOOLCHAIN_BIN}/${CLANG_PREFIX}-clang"
      cargo build -p kotodama-ffi --lib --target "${TARGET}" ${CARGO_PROFILE_FLAG}
    )
    mkdir -p "${JNILIBS_DIR}/${ABI}"
    cp -f "${ROOT_DIR}/target/${TARGET}/${PROFILE}/libkotodama_ffi.so" "${JNILIBS_DIR}/${ABI}/libkotodama_ffi.so"
  fi

  if [[ ! -f "${JNILIBS_DIR}/${ABI}/libc++_shared.so" && -f "${SYSROOT_LIB}/${TARGET}/libc++_shared.so" ]]; then
    cp -f "${SYSROOT_LIB}/${TARGET}/libc++_shared.so" "${JNILIBS_DIR}/${ABI}/libc++_shared.so"
  fi
done

echo "==> Generating Kotlin UniFFI bindings from unstripped host build..."
BINDGEN_LIB="${ROOT_DIR}/target/debug/libkotodama_ffi.${HOST_LIB_EXT}"
rm -rf "${KOTLIN_OUT_DIR}/uniffi"
(
  cd "${ROOT_DIR}"
  cargo build -p kotodama-ffi --lib --features bindgen-cli
  cargo run -p kotodama-ffi --features bindgen-cli --bin uniffi-bindgen -- \
    generate --library "${BINDGEN_LIB}" --language kotlin --no-format --out-dir "${KOTLIN_OUT_DIR}"
)

if [[ ! -s "${KOTLIN_OUT_DIR}/uniffi/kotodama_ffi/kotodama_ffi.kt" ]]; then
  echo "ERROR: uniffi-bindgen did not generate ${KOTLIN_OUT_DIR}/uniffi/kotodama_ffi/kotodama_ffi.kt" >&2
  exit 1
fi

echo "==> Android FFI build complete."
