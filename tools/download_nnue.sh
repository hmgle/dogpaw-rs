#!/usr/bin/env bash

set -euo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd -- "${SCRIPT_DIR}/.." && pwd)
ASSET_DIR="${REPO_ROOT}/assets"
NNUE_FILE="${NNUE_FILE:-xiangqi-c07e94a5c7cb.nnue}"
NNUE_SHA256="${NNUE_SHA256:-c07e94a5c7cbeae443ed79a8fa412875d833a7f8e04333815e39729c59d52e11}"
NNUE_URL="${NNUE_URL:-https://raw.githubusercontent.com/fairy-stockfish/Fairy-Stockfish-NNUE/master/${NNUE_FILE}}"
DEST="${ASSET_DIR}/${NNUE_FILE}"
TMP="${DEST}.tmp"

sha256_file() {
  local path=$1
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "${path}" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "${path}" | awk '{print $1}'
  elif command -v certutil >/dev/null 2>&1; then
    certutil -hashfile "${path}" SHA256 | awk 'NR == 2 { gsub(/[[:space:]]/, ""); print tolower($0) }'
  else
    printf 'error: no SHA-256 utility found\n' >&2
    return 1
  fi
}

mkdir -p "${ASSET_DIR}"

if [[ -f "${DEST}" ]]; then
  actual=$(sha256_file "${DEST}")
  if [[ "${actual}" == "${NNUE_SHA256}" ]]; then
    printf 'NNUE already present: %s\n' "${DEST}"
    exit 0
  fi
  printf 'existing NNUE checksum mismatch; re-downloading %s\n' "${DEST}" >&2
fi

printf 'downloading NNUE from %s\n' "${NNUE_URL}"
curl --fail --location --retry 3 --retry-delay 2 --output "${TMP}" "${NNUE_URL}"

actual=$(sha256_file "${TMP}")
if [[ "${actual}" != "${NNUE_SHA256}" ]]; then
  rm -f "${TMP}"
  printf 'error: NNUE checksum mismatch\nexpected: %s\nactual:   %s\n' \
    "${NNUE_SHA256}" "${actual}" >&2
  exit 1
fi

mv "${TMP}" "${DEST}"
printf 'wrote %s\n' "${DEST}"
