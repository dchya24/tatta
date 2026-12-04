<p align="center"><img src="brand/logo.svg" alt="Tatta" width="96" height="96"></p>

# Tatta

*Turn long-form video into high-retention vertical clips with native multimodal AI.*

Tatta mengambil momen terbaik dari video panjang (podcast, wawancara, livestream, presentasi)
dan mengubahnya menjadi klip vertikal 9:16 siap publikasi. Mesin pemrosesan ditulis dalam Rust;
kurasi memakai Google Gemini (BYOK, bawa API key sendiri).

> **Status: pra-MVP.** Fitur P0 sudah ada di CLI dan aplikasi desktop (Tauri); beberapa bagian belum
> diuji di jendela asli atau pada footage nyata (lihat tabel status di bawah). Lihat
> [PRD.md](PRD.md) untuk spesifikasi dan roadmap, [DESIGN.md](DESIGN.md) untuk panduan visual, dan
> [AGENTS.md](AGENTS.md) untuk panduan kontributor/agen.

## Cara kerja

```text
Ingest → Prepare → Transcribe → Curate (Gemini) → Refine → Reframe → Render
```

Legenda: ✅ selesai dan teruji sebatas yang tertulis · 🚧 fungsi jalan, verifikasi belum lengkap.

| Tahap | Status | Keterangan |
| :--- | :--- | :--- |
| Ingest, Prepare, Curate, Render (potong 16:9) | 🚧 M1 | ffprobe, proxy 360p/1fps, Gemini File API; biaya token belum diukur |
| Transcribe, Refine, subtitle | 🚧 M2 | whisper.cpp lokal, silence-snap, ASS word-highlight; diuji dengan whisper.cpp dan Gemini asli (trailer EN, kurasi video Indonesia 11,7 menit); timestamp kata perkiraan, akurasi belum diukur |
| Reframe 9:16 | ✅ M3 (kode) | deteksi wajah ONNX, tracking, pembicara aktif, pan halus, fallback blur-fit; belum diuji dengan model/footage nyata, belum aktif di desktop |
| UI desktop | 🚧 M4 (Linux) | Tauri v2 + React: Settings (BYOK), Job (file/URL, progres, batal, lanjutkan), Review klip, Riwayat proyek, ekspor klip disetujui, layar Persiapan. Diuji di jendela asli: file, kurasi, riwayat, pratinjau, setujui, ekspor, pembaruan yt-dlp, sunting subtitle + render ulang, impor YouTube, batal/lanjutkan, Persiapan. Belum di jendela asli: trim; macOS/Windows |
| Impor URL YouTube | ✅ M5 | yt-dlp dibundel di paket desktop dan bisa diperbarui dari Pengaturan (checksum diverifikasi) |
| Paket desktop | 🚧 M6 | `.deb` Linux terbangun (sidecar, model, dependensi terdeklarasi); belum: signing, auto-update, `.rpm`/Arch, macOS/Windows, lisensi FFmpeg |

## Prasyarat

- Rust stable (lihat `rust-toolchain.toml`)
- `ffmpeg` dan `ffprobe` di PATH (dengan `libx264`; `libass` untuk subtitle)
- API key Gemini
- Opsional, untuk transkripsi/subtitle: [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
  (`whisper-cli`) dan satu model ggml
- Opsional, untuk reframe berbasis wajah: model ONNX UltraFace RFB-320 (+ build `--features onnx`)
- Opsional, untuk impor URL YouTube: `yt-dlp` (`scripts/setup-models.sh ytdlp` memasangnya lewat uv, atau set `TATTA_YTDLP_BIN`)

Setup cepat (whisper.cpp + model ggml ke `tools/` dan `models/`, keduanya di-gitignore):

```bash
cp .env.example .env              # isi GEMINI_API_KEY; ID model harus huruf kecil
scripts/setup-models.sh all       # build whisper-cli + unduh model (~570 MB)
source scripts/dev-env.sh         # muat .env dan path tool/model otomatis
```

Periksa lingkungan dan API key:

```bash
cargo run -p tatta-cli -- doctor
cargo run -p tatta-cli -- check-key --list-models   # satu panggilan kecil ke Gemini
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

Input juga boleh URL YouTube (hanya video; playlist/kanal/livestream ditolak):

```bash
cargo run -p tatta-cli -- clip "https://www.youtube.com/watch?v=..." -n 3 --out out
```

Video diunduh ke `<out>/source/source.mp4` (maks 1080p); dengan `--resume` unduhan dipakai ulang.
Pastikan Anda berhak memakai kontennya.

Reframe 9:16 dengan deteksi wajah (butuh build dengan feature `onnx` dan model UltraFace
`version-RFB-320.onnx`; tanpa model, reframe memakai latar blur):

```bash
export TATTA_FACE_MODEL=/path/ke/version-RFB-320.onnx
cargo run -p tatta-cli --features onnx -- clip video.mp4 --reframe auto --out out
```

Mode: `--reframe auto|crop|blur`, atau `--no-reframe` untuk mempertahankan rasio sumber.

Opsi umum: `--no-render` (hanya kurasi), `--min/--max` (durasi klip, detik), `--instructions`,
`--model` (atau `TATTA_GEMINI_MODEL`), `--no-subtitles`, `--subtitle-style classic|bold|minimal|boxed`, `--encoder auto|software|nvenc|qsv|amf|videotoolbox`
(auto memakai hardware bila lolos uji; jika gagal saat render, otomatis kembali ke software),
`--resume` (lihat di bawah). Jalankan `tatta clip --help` untuk daftar lengkap.
Keluaran: klip `.mp4`, `candidates.json`, `job.db` (status dan checkpoint), dan folder `work/`
(proxy, audio, transkrip, subtitle).

**Melanjutkan job (`--resume`).** Setiap stage menyimpan hasilnya di `<out>/job.db` (SQLite) dengan
*fingerprint* masukannya. Jalankan ulang perintah yang sama dengan `--resume` setelah gagal,
terputus, atau dibatalkan: stage yang masukannya tidak berubah dilewati, termasuk transkripsi,
kurasi Gemini (tidak memakai token lagi), dan klip yang sudah dirender. Mengubah file sumber,
bahasa, jumlah/durasi klip, instruksi, model (`--model`, `--whisper-model`), atau opsi render
membatalkan stage terkait. Tanpa `--resume`, job dimulai dari awal.

> ID model Gemini harus huruf kecil dan sesuai
> [daftar model Gemini](https://ai.google.dev/gemini-api/docs/models), mis. `gemini-3.8-flash`
> (bukan `Gemini-3.8-Flash`). Default `gemini-3.5-flash` ada di daftar tetapi belum dijalankan.

## Instalasi (paket desktop)

Paket sudah membawa whisper-cli, yt-dlp, dan model whisper. Yang harus ada di sistem:

| Komponen | Wajib? | Linux (Arch / Debian-Ubuntu / Fedora) |
| :--- | :--- | :--- |
| FFmpeg + ffprobe, dengan libx264 dan libass | wajib | `ffmpeg` / `ffmpeg` / `ffmpeg` (RPM Fusion, bukan `ffmpeg-free`) |
| Keychain (secret service) + libdbus | wajib (menyimpan API key) | `gnome-keyring` atau KWallet |
| Plugin GStreamer untuk pratinjau | disarankan | `gst-plugins-good gst-libav` / `gstreamer1.0-plugins-good gstreamer1.0-libav` / `gstreamer1-plugins-good gstreamer1-libav` |

Paket `.deb` (terverifikasi) dan `.rpm` (belum dibangun) mendeklarasikan dependensi ini
(`tauri.bundle.conf.json`); paket pacman belum ada (crate `tauri-build` 2.11 belum mengenal blok `pacman`). Saat
aplikasi dibuka, layar **Persiapan** memeriksa semuanya dan menampilkan perintah pemasangan untuk
distro Anda; hasil yang sama ada di tab Pengaturan ("Pemeriksaan sistem"). API key Gemini diisi
sendiri di Pengaturan (BYOK). yt-dlp bawaan paket bisa diperbarui dari Pengaturan (tombol
"Perbarui yt-dlp": unduh rilis resmi, verifikasi checksum, disimpan di folder data aplikasi);
impor URL yang gagal karena yt-dlp usang menampilkan sarannya.

## Aplikasi desktop (M4, dalam pengerjaan)

Butuh Node 22 + pnpm dan, di Linux, paket Tauri (webkit2gtk-4.1, libsoup3, GTK3, libdbus).

```bash
pnpm install
scripts/setup-models.sh all && scripts/setup-models.sh ytdlp   # sekali saja: whisper, model, yt-dlp
pnpm --filter tatta-desktop dev            # jendela Tauri + Vite
pnpm --filter tatta-ui dev                 # hanya UI di browser, dengan backend tiruan (mock)
pnpm check:ui && pnpm check:desktop        # typecheck/tes UI, clippy/tes Tauri
```

API key disimpan di keychain OS (service `app.tatta.desktop`) dan tidak pernah dikirim ke UI.
Whisper dan yt-dlp dicari dengan urutan: variabel
`TATTA_WHISPER_BIN`, `TATTA_WHISPER_MODEL`, `TATTA_YTDLP_BIN` (menang bila diatur), lalu `tools/`
dan `models/` hasil `setup-models.sh` di checkout, lalu sidecar hasil bundling (sebelah executable;
model di folder resource; `scripts/prepare-sidecars.sh`, lalu `pnpm --filter tatta-desktop tauri build --config "$PWD/apps/tatta-desktop/src-tauri/tauri.bundle.conf.json" --bundles deb`; baru terbukti membangun `.deb` di Linux, belum dipasang), lalu nama biner di PATH. Jadi tidak perlu
`source scripts/dev-env.sh` untuk desktop. Tanpa model whisper, job tetap jalan tanpa subtitle;
URL YouTube tanpa yt-dlp ditolak di form dengan pesan jelas. Proyek disimpan di folder data aplikasi (`projects/<id>/`, lengkap dengan `job.db`).
**Riwayat dan ekspor.** Tab "Riwayat" mendaftar proyek di folder data (terbaru dulu) dan membukanya
ke halaman review. "Ekspor yang disetujui" menyalin klip yang disetujui ke folder pilihan dengan
nama dari judul klip; file yang sudah ada tidak ditimpa. Saat Gemini sibuk (503/kuota), job mencoba
ulang hingga 6 kali (jeda 4 sampai 60 dtk) dan progresnya tampil di UI.

**Review klip.** Setelah job selesai, "Tinjau klip" menampilkan tiap klip dengan pratinjau
(protokol asset Tauri, dibatasi ke `projects/`), tombol setujui/tolak, penggeser awal/akhir, dan
teks subtitle per baris. "Terapkan dan render ulang" merender ulang hanya klip itu (file ditimpa
atomik; gagal = file lama utuh). Suntingan disimpan di `projects/<id>/review.json`; hasil
pipeline (`candidates.json`, transkrip) tidak diubah. Menyunting teks mempertahankan waktu kata;
jumlah kata yang berubah membagi ulang waktunya dalam baris itu. Jangan menjalankan `--resume`
pada proyek yang sudah direview: klip akan dirender ulang dari batas asli.

Crate `tatta-desktop` punya workspace Cargo sendiri, jadi `cargo test --workspace` tidak
membutuhkan webkit2gtk.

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
