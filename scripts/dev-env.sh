#!/usr/bin/env bash
# Muat lingkungan dev Tatta. Pakai: source scripts/dev-env.sh
# Membaca .env (jika ada) dan menetapkan default untuk tool/model lokal hasil setup-models.sh.
_root="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
if [ -f "$_root/.env" ]; then
  set -a
  # shellcheck disable=SC1091
  . "$_root/.env"
  set +a
fi
_wbin="$_root/tools/whisper.cpp/build/bin/whisper-cli"
_wmodel="$_root/models/ggml-${TATTA_WHISPER_MODEL_NAME:-large-v3-turbo-q5_0}.bin"
_face="$_root/models/version-RFB-320.onnx"
_ytdlp="$_root/tools/yt-dlp-venv/bin/yt-dlp"
[ -z "${TATTA_WHISPER_BIN:-}" ] && [ -x "$_wbin" ] && export TATTA_WHISPER_BIN="$_wbin"
[ -z "${TATTA_WHISPER_MODEL:-}" ] && [ -f "$_wmodel" ] && export TATTA_WHISPER_MODEL="$_wmodel"
[ -z "${TATTA_YTDLP_BIN:-}" ] && [ -x "$_ytdlp" ] && export TATTA_YTDLP_BIN="$_ytdlp"
[ -z "${TATTA_FACE_MODEL:-}" ] && [ -f "$_face" ] && export TATTA_FACE_MODEL="$_face"
[ -z "${GEMINI_API_KEY:-}" ] && echo "peringatan: GEMINI_API_KEY belum diisi (.env)" >&2
unset _root _wbin _wmodel _face _ytdlp
