#!/usr/bin/env bash

set -euo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd -- "${SCRIPT_DIR}/.." && pwd)
DIST_DIR="${REPO_ROOT}/web/dist"
WASM_INPUT="${REPO_ROOT}/target/wasm32-unknown-unknown/release/dogpaw_wasm.wasm"
NNUE_FILE="${REPO_ROOT}/assets/xiangqi-c07e94a5c7cb.nnue"
EXPECTED_WBG="0.2.118"

if ! command -v wasm-bindgen >/dev/null 2>&1; then
  cat >&2 <<EOF
missing wasm-bindgen CLI

Install it with:
  cargo install wasm-bindgen-cli --version ${EXPECTED_WBG} --locked
EOF
  exit 1
fi

INSTALLED_WBG=$(wasm-bindgen --version | awk '{print $2}')
if [[ "${INSTALLED_WBG}" != "${EXPECTED_WBG}" ]]; then
  cat >&2 <<EOF
warning: expected wasm-bindgen ${EXPECTED_WBG}, found ${INSTALLED_WBG}
If glue generation fails, reinstall with:
  cargo install --force wasm-bindgen-cli --version ${EXPECTED_WBG} --locked
EOF
fi

mkdir -p "${DIST_DIR}"

cd "${REPO_ROOT}"
bash tools/download_nnue.sh
cargo build -p dogpaw-wasm --target wasm32-unknown-unknown --release

wasm-bindgen \
  --target web \
  --out-dir "${DIST_DIR}" \
  "${WASM_INPUT}"

cp "${NNUE_FILE}" "${DIST_DIR}/"
gzip -c -9 "${NNUE_FILE}" > "${DIST_DIR}/$(basename "${NNUE_FILE}").gz"
cp "${REPO_ROOT}/web/demo/index.html" "${DIST_DIR}/"
cp "${REPO_ROOT}/web/demo/viewer.html" "${DIST_DIR}/"
cp "${REPO_ROOT}/web/demo/app.js" "${DIST_DIR}/"
cp "${REPO_ROOT}/web/demo/viewer.js" "${DIST_DIR}/"
cp "${REPO_ROOT}/web/demo/styles.css" "${DIST_DIR}/"

cat <<EOF
web demo built in:
  ${DIST_DIR}

serve it with:
  uv run python -m http.server 8000 -d web/dist

fallback:
  python3 -m http.server 8000 -d web/dist
EOF
