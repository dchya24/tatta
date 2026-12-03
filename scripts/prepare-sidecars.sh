#!/usr/bin/env bash
# Menyiapkan sidecar dan model untuk installer desktop (M6). Hasilnya dibaca oleh
# `apps/tatta-desktop/src-tauri/tauri.bundle.conf.json`:
#   binaries/whisper-cli-<triple>   whisper.cpp dibangun statis (tanpa libwhisper.so)
#   binaries/yt-dlp-<triple>        biner mandiri dari rilis resmi yt-dlp
#   resources/models/ggml-*.bin     model whisper
# Pemakaian: scripts/prepare-sidecars.sh [whisper|ytdlp|model|all]; lalu
#   cd apps/tatta-desktop/src-tauri && cargo tauri build --config tauri.bundle.conf.json
# ffmpeg/ffprobe BELUM dibundel (dicari lewat PATH; lisensi GPL, lihat PRD §14).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
tauri="$root/apps/tatta-desktop/src-tauri"
triple="$(rustc -vV | sed -n 's/^host: //p')"
case "$triple" in *windows*) ext=".exe" ;; *) ext="" ;; esac
mkdir -p "$tauri/binaries" "$tauri/resources/models"

whisper() {
  local dir="$root/tools/whisper.cpp"
  [ -d "$dir/.git" ] || git clone --depth 1 https://github.com/ggml-org/whisper.cpp "$dir"
  cmake -S "$dir" -B "$dir/build-static" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF
  cmake --build "$dir/build-static" -j"$(nproc 2>/dev/null || sysctl -n hw.ncpu)" --target whisper-cli
  local bin
  bin="$(find "$dir/build-static" -name "whisper-cli$ext" -type f | head -n1)"
  [ -n "$bin" ] || { echo "whisper-cli tidak ditemukan setelah build" >&2; exit 1; }
  cp "$bin" "$tauri/binaries/whisper-cli-$triple$ext"
  echo "sidecar: binaries/whisper-cli-$triple$ext"
}
ytdlp() {
  local asset
  case "$triple" in
    *linux*) asset="yt-dlp_linux" ;;
    *apple*) asset="yt-dlp_macos" ;;
    *windows*) asset="yt-dlp.exe" ;;
    *) echo "platform tidak didukung: $triple" >&2; exit 1 ;;
  esac
  local out="$tauri/binaries/yt-dlp-$triple$ext"
  local base="https://github.com/yt-dlp/yt-dlp/releases/latest/download"
  curl -fsSL -o "$out" "$base/$asset"
  # Verifikasi SHA-256 terhadap daftar checksum resmi di rilis yang sama.
  local want got
  want="$(curl -fsSL "$base/SHA2-256SUMS" | awk -v a="$asset" '$2 == a {print $1}')"
  got="$(sha256sum "$out" 2>/dev/null | awk '{print $1}' || shasum -a 256 "$out" | awk '{print $1}')"
  if [ -z "$want" ] || [ "$want" != "$got" ]; then
    rm -f "$out"
    echo "checksum yt-dlp tidak cocok (want=$want got=$got)" >&2
    exit 1
  fi
  chmod +x "$out"
  echo "sidecar: binaries/yt-dlp-$triple$ext"
}
model() {
  local m
  m="$(ls "$root"/models/ggml-*.bin 2>/dev/null | head -n1)"
  [ -n "$m" ] || { echo "jalankan scripts/setup-models.sh model dulu" >&2; exit 1; }
  cp "$m" "$tauri/resources/models/"
  echo "model: resources/models/$(basename "$m")"
}
case "${1:-all}" in
  whisper) whisper ;;
  ytdlp) ytdlp ;;
  model) model ;;
  all) whisper; ytdlp; model ;;
  *) echo "pemakaian: $0 [whisper|ytdlp|model|all]" >&2; exit 2 ;;
esac
