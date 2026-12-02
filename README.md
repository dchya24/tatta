# Tatta

*Turn long-form video into high-retention vertical clips with native multimodal AI.*

Tatta mengambil momen terbaik dari video panjang (podcast, wawancara, livestream, presentasi)
dan mengubahnya menjadi klip vertikal 9:16 siap publikasi. Mesin pemrosesan ditulis dalam Rust;
kurasi memakai Google Gemini (BYOK, bawa API key sendiri).

> **Status: pra-MVP.** Saat ini yang tersedia hanya CLI dev harness. Aplikasi desktop (Tauri)
> dimulai di M4. Lihat [PRD.md](PRD.md) untuk spesifikasi dan roadmap, dan
> [AGENTS.md](AGENTS.md) untuk panduan kontributor/agen.

## Cara kerja

```text
Ingest → Prepare → Transcribe → Curate (Gemini) → Refine → Reframe → Render
```

| Tahap | Status | Keterangan |
| :--- | :--- | :--- |
| Ingest, Prepare, Curate, Render (potong 16:9) | ✅ M1 | ffprobe, proxy 360p/1fps, Gemini File API |
| Transcribe, Refine, subtitle | ✅ M2 (kode) | whisper.cpp lokal, silence-snap, ASS word-highlight; belum diuji dengan whisper.cpp asli |
| Reframe 9:16 | ✅ M3 (kode) | deteksi wajah ONNX, tracking, pembicara aktif, pan halus, fallback blur-fit; belum diuji dengan model/footage nyata |
| UI desktop | M4 | Tauri v2 + React |
| Impor URL YouTube | M5 | yt-dlp |

## Prasyarat

- Rust stable (lihat `rust-toolchain.toml`)
- `ffmpeg` dan `ffprobe` di PATH (dengan `libx264`; `libass` untuk subtitle)
- API key Gemini
- Opsional, untuk transkripsi/subtitle: [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
  (`whisper-cli`) dan satu model ggml
- Opsional, untuk reframe berbasis wajah: model ONNX UltraFace RFB-320 (+ build `--features onnx`)
- Opsional, untuk impor URL (M5): `yt-dlp`

Periksa lingkungan:

```bash
cargo run -p tatta-cli -- doctor
```

## Pemakaian (CLI)

```bash
export GEMINI_API_KEY=...        # key tidak diterima lewat argumen
cargo run -p tatta-cli -- clip video.mp4 -n 3 --out out
```

Dengan transkripsi lokal dan subtitle:

```bash
export TATTA_WHISPER_MODEL=/path/ke/ggml-large-v3-turbo-q5_0.bin
cargo run -p tatta-cli -- clip video.mp4 -n 3 --language id --out out
```

Reframe 9:16 dengan deteksi wajah (butuh build dengan feature `onnx` dan model UltraFace
`version-RFB-320.onnx`; tanpa model, reframe memakai latar blur):

```bash
export TATTA_FACE_MODEL=/path/ke/version-RFB-320.onnx
cargo run -p tatta-cli --features onnx -- clip video.mp4 --reframe auto --out out
```

Mode: `--reframe auto|crop|blur`, atau `--no-reframe` untuk mempertahankan rasio sumber.

Opsi umum: `--no-render` (hanya kurasi), `--min/--max` (durasi klip, detik), `--instructions`,
`--model` (atau `TATTA_GEMINI_MODEL`), `--no-subtitles`. Jalankan `tatta clip --help` untuk
daftar lengkap. Keluaran: klip `.mp4`, `candidates.json`, dan folder `work/` (proxy, audio,
transkrip, subtitle).

> Nama model default (`gemini-3.5-flash`) perlu dicocokkan dengan
> [daftar model Gemini](https://ai.google.dev/gemini-api/docs/models) terbaru.

## Pengembangan

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Struktur workspace:

```text
crates/tatta-types     DTO, error, event bersama
crates/tatta-ai        abstraksi provider AI + Gemini
crates/tatta-core      pipeline, ffmpeg, transkripsi, render
crates/tatta-testkit   fake provider untuk tes
apps/tatta-cli         CLI dev harness
```

Tes E2E memakai video sintetis dari ffmpeg dan provider palsu, jadi tidak butuh jaringan atau
API key.

## Privasi

Video diproses lokal. Yang dikirim ke Gemini hanya proxy beresolusi rendah, atas pengaturan
pengguna, dan dihapus dari layanan setelah analisis. API key tidak pernah ditulis ke disk atau log.

## Lisensi

MIT. Catatan: binary FFmpeg yang Anda pakai/distribusikan punya lisensinya sendiri (LGPL/GPL
tergantung build); lihat PRD §6.6.
