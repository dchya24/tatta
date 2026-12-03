#!/usr/bin/env bash
# Setup tool/model lokal untuk verifikasi Tatta.
#   scripts/setup-models.sh whisper   # clone + build whisper.cpp -> tools/whisper.cpp
#   scripts/setup-models.sh model     # unduh model ggml (default large-v3-turbo-q5_0, ~570 MB)
#   scripts/setup-models.sh face      # unduh UltraFace RFB-320 (opsional, ~1 MB)
#   scripts/setup-models.sh all
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
name="${TATTA_WHISPER_MODEL_NAME:-large-v3-turbo-q5_0}"
mkdir -p "$root/tools" "$root/models"

whisper() {
  local dir="$root/tools/whisper.cpp"
  [ -d "$dir/.git" ] || git clone --depth 1 https://github.com/ggml-org/whisper.cpp "$dir"
  cmake -S "$dir" -B "$dir/build" -DCMAKE_BUILD_TYPE=Release
  cmake --build "$dir/build" -j"$(nproc 2>/dev/null || sysctl -n hw.ncpu)" --target whisper-cli
  "$dir/build/bin/whisper-cli" --help >/dev/null 2>&1 || true
  echo "whisper-cli: $dir/build/bin/whisper-cli"
}
model() {
  local out="$root/models/ggml-$name.bin"
  curl -fL -C - -o "$out" "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-$name.bin"
  echo "model: $out"
}
face() {
  curl -fL -o "$root/models/version-RFB-320.onnx" \
    "https://github.com/onnx/models/raw/main/validated/vision/body_analysis/ultraface/models/version-RFB-320.onnx"
}
case "${1:-all}" in
  whisper) whisper ;;
  model) model ;;
  face) face ;;
  all) whisper; model ;;
  *) echo "pakai: $0 {whisper|model|face|all}" >&2; exit 2 ;;
esac
