# AGENTS.md

Panduan untuk agen AI dan kontributor yang mengerjakan **Tatta**: aplikasi AI video clipper
(video panjang → klip vertikal 9:16). Spesifikasi produk lengkap ada di [PRD.md](PRD.md); panduan visual (logo, warna, tipografi,
komponen) di [DESIGN.md](DESIGN.md). Token warna hanya boleh lewat variabel CSS, jangan heks langsung. Jika
kode dan PRD berbeda, tanyakan dulu atau perbarui PRD dalam perubahan yang sama.

## Status

Desktop-first, Gemini-only untuk MVP. Roadmap: M0 scaffold ✅ · M1 vertical slice CLI ✅ ·
M2 transkrip/silence-snap/subtitle ✅ (diuji 1 trailer EN: whisper.cpp + Gemini asli; belum diuji pada video panjang/Indonesia) ·
M3 reframe 9:16 ✅ kode (belum diuji dengan model wajah dan footage nyata) · M4 UI Tauri 🚧 (Settings, Job, Review klip, Riwayat proyek, ekspor klip disetujui berjalan; belum diuji di jendela asli) · M5 yt-dlp ✅ (CLI, `ingest/youtube.rs`; sidecar desktop menyusul) · M6 beta.
Web (Axum), provider OpenAI/Claude, dan agent mode (`takka-core`) adalah Fase 2.

## Peta repo

```text
crates/tatta-types     DTO, error, event; tanpa logika bisnis, tanpa dependency framework
crates/tatta-ai        trait provider AI + GeminiProvider + prompt/validasi hasil kurasi
crates/tatta-core      pipeline, ingest, media (ffmpeg), transcribe, vision (wajah/tracking/speaker),
                       reframe (planner/filter/analyze), render, store (SQLite job+checkpoint, F-12),
                       secrets (SecretStore/keychain, F-03), render/captions (baris subtitle + edit teks, F-11), tools
crates/tatta-testkit   FakeCurator, CollectingSink, dll. untuk tes tanpa jaringan
apps/tatta-cli         harness dev: `tatta doctor`, `tatta clip`
apps/tatta-desktop     (M4) Tauri v2, workspace Cargo SENDIRI (src-tauri)
apps/tatta-ui          (M4) React + TS (Vite), lapisan `transport/` (Tauri IPC | mock | HTTP Fase 2)
```

Arah dependency: `types ← ai ← core ← apps`. `testkit` hanya dipakai sebagai dev-dependency.

## Perintah

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p tatta-cli -- doctor
cargo clippy -p tatta-cli --features onnx --all-targets -- -D warnings   # deteksi wajah ONNX
cargo clippy -p tatta-core --features keyring --all-targets -- -D warnings   # keychain OS (butuh libdbus di Linux)
pnpm install && pnpm check:ui         # UI: typecheck + vitest + build
pnpm check:desktop                     # Tauri (butuh webkit2gtk; UI harus sudah di-build)
```

CI (`.github/workflows/ci.yml`) menjalankan ketiga perintah pertama di Linux, macOS, Windows.
Semuanya harus hijau sebelum perubahan dianggap selesai.

## Aturan arsitektur (jangan dilanggar tanpa diskusi)

1. **`tatta-core` dan `tatta-ai` tidak boleh bergantung pada Tauri, Axum, atau framework UI.**
   Runtime desktop/web hanya membungkusnya.
2. **Orkestrator dibuat sendiri**, bukan `takka-core` (ADR di PRD §3.1). Pipeline itu deterministik
   dan linear; jangan tambahkan agent loop.
3. **FFmpeg, ffprobe, yt-dlp, whisper.cpp dipanggil sebagai subprocess**, bukan binding. Argumen
   dibangun sebagai `Vec<String>` (tanpa shell, tanpa string concat dari input pengguna).
4. **Progres lewat `ProgressSink`**; pembatalan lewat drop future (subprocess memakai
   `kill_on_drop`). Jangan memakai global state.
5. **Provider AI lewat trait** (`ClipCuratorProvider`, `TranscriptionProvider`) dengan kapabilitas
   eksplisit. Kode pipeline tidak boleh mengetahui detail Gemini.
6. **Subtitle membutuhkan timestamp kata yang presisi**: sumber utamanya Whisper lokal, bukan LLM.

## Keamanan dan privasi

- API key hanya dari variabel lingkungan (CLI) atau OS keychain (desktop, M4; lihat `secrets.rs`,
  `KeyringStore` di balik fitur `keyring`). Jangan menerimanya
  lewat argumen CLI, jangan menulisnya ke file konfigurasi, log, atau pesan error.
- Kirim API key lewat header, bukan query string. Gunakan `reqwest::Error::without_url`.
- Jangan commit: `.env*`, video/media uji besar, model (`*.onnx`, `*.bin`), folder `out/`.
- Validasi semua input yang menjadi argumen subprocess (path, URL).

## Konvensi kode

- Rust edition 2024, `unsafe_code = "forbid"`, clippy bersih (`-D warnings`), `rustfmt` default
  dengan `max_width = 100`.
- Error lintas-batas memakai `TattaError` (serializable). Error internal crate memakai
  `thiserror`. Hindari `unwrap()` di kode non-tes; `expect` hanya untuk invarian yang terbukti.
- Fungsi yang membangun argumen FFmpeg dibuat **murni** (mengembalikan `Vec<String>`) dan dites
  tanpa menjalankan proses. Parser keluaran eksternal (ffprobe, whisper, silencedetect) juga
  fungsi murni dengan tes berbasis contoh keluaran nyata.
- Komentar dan pesan pengguna berbahasa Indonesia; identifier dan dokumentasi API berbahasa Inggris.
- Konfigurasi angka kualitas (proxy, durasi klip) harus bisa diubah, jangan di-hardcode di PRD
  maupun kode logika.

## Pengujian

- Unit test berdampingan dengan kodenya (`#[cfg(test)]`).
- E2E tanpa jaringan: video sintetis dari `ffmpeg -f lavfi` + `FakeCurator`/fake transcriber
  (`crates/tatta-core/tests`). Tes otomatis dilewati bila ffmpeg/libx264/libass tidak tersedia.
- Tes yang memanggil layanan berbayar (Gemini) tidak boleh berjalan di CI default. Jalankan
  manual dengan key sendiri lewat `tatta clip`.
- Setiap bug di parser atau aturan pemilihan klip mendapat tes regresi.

## Hal yang belum diverifikasi (jangan dianggap fakta)

- Gemini: alur File API + `generateContent` terverifikasi dengan panggilan nyata (trailer 161 dtk,
  `gemini-3.8-flash`). ID model harus huruf kecil (`gemini-3.8-flash`, bukan nama tampilan
  `Gemini-3.8-Flash`; itu menghasilkan HTTP 400 "unexpected model name format"). Default
  `gemini-3.5-flash` ada di ListModels tetapi belum dijalankan. Kualitas kurasi pada video panjang,
  biaya token, dan latensi belum diukur. `GeminiProvider` menormalkan ID (huruf kecil, tanpa `models/`).
  `gemini-2.5-flash` ditolak API untuk pengguna baru (HTTP 404); `gemini-3.5-flash-lite` berhasil
  mengurasi video Indonesia 11,7 menit (1 dari 3 klip diminta, 0–65,5 dtk, skor 0,90). Model flash
  sempat HTTP 503 "high demand" berulang; gunakan `--resume` untuk retry tanpa transkripsi/kurasi ulang.
  Gemini kerap mengarang klip di luar durasi video (mis. start 713 dtk pada video 701 dtk; ±2 klip
  per panggilan); dibuang oleh `finalize_clips`, dan prompt meminta N+2 kandidat (`EXTRA_CANDIDATES`)
  agar tetap dapat N klip. Penyebab halusinasi durasi belum diselidiki.
- `whisper-cli` (`-oj -ml 1 -sow`, large-v3-turbo-q5_0): format JSON terverifikasi dengan binary
  asli. Timestamp kata tidak andal: ±24% kata berdurasi nol (ditambal `spread_zero_durations`,
  perkiraan, bukan waktu ucap asli); `--dtw` tidak mengubah keluaran `-oj`; `-ojf` + `t_dtw` belum
  dicoba. Whisper berhalusinasi pada audio non-ucapan (klip 16 dtk menghasilkan teks karangan);
  `--vad` belum dievaluasi. Kecepatan CPU 12 thread ≈ 1x realtime (160 dtk audio ≈ 175 dtk).
- Parameter reframe (One-Euro, dead zone, ambang scene-cut, skor wajah, gerak mulut sebagai
  sinyal pembicara) adalah tebakan awal; belum disetel pada footage nyata. Detektor UltraFace
  RFB-320 belum dievaluasi terhadap YuNet/SCRFD (PRD §13).
- Target performa/kualitas di PRD §8 dan §10 adalah perkiraan sampai ada benchmark.
- Aplikasi desktop (M4): UI diuji di browser (backend tiruan) dan backend lewat tes dan
  `run_job` sungguhan, tetapi rantai webview → IPC → pipeline belum diuji lewat jendela asli.
  Pratinjau video lewat protokol asset memakai WebKitGTK di Linux dan butuh plugin GStreamer
  (`gst-plugins-good` untuk qtdemux/autoaudiosink, `gst-libav` untuk H.264). Tanpa `gst-plugins-good`,
  membuat elemen `<video>` membuat tampilan hitam (teramati 2026-12-03); pratinjau dimuat hanya saat
  tombol "Muat pratinjau" diklik. Dengan plugin lengkap, `asset://` dan `blob:` tetap tidak memutar
  di WebKitGTK (video hitam, `stalled`), jadi pratinjau memakai server http loopback (`media.rs`:
  127.0.0.1, token acak, cek Host, hanya `projects/<id>/*.mp4`, Range). Terverifikasi: WebKitGTK
  memutar klip nyata dari server itu (harness di luar aplikasi). Belum: pemutaran di jendela Tauri
  asli (origin `tauri://localhost` + CSP), macOS/Windows. Reframe wajah di desktop belum aktif (selalu blur-fit). Pencarian
  alat (`ToolPaths::resolve`) membaca env, checkout pengembangan, lalu sidecar di sebelah executable
  dan model di folder resource. Bundling (`scripts/prepare-sidecars.sh` + `tauri.bundle.conf.json`)
  terverifikasi di Linux x86_64 sampai `.deb` (554 MiB): whisper-cli statis jalan, yt-dlp mandiri
  lolos checksum dan jalan, isi paket sesuai (`/usr/bin/{whisper-cli,yt-dlp}`, model di
  `/usr/lib/Tatta/models`). Belum dicoba: memasang paket dan menjalankan job dari instalasi,
  macOS/Windows, signing, auto-update. ffmpeg/ffprobe belum dibundel (dicari lewat PATH); sebagai gantinya paket mendeklarasikan
  dependensi (deb/rpm di `tauri.bundle.conf.json`; blok `pacman` ditolak `tauri-build` 2.11) dan layar Persiapan (`system_check.rs`)
  memeriksa ffmpeg+libx264+libass, keychain, plugin GStreamer, whisper, yt-dlp serta menampilkan
  perintah pemasangan per distro. Pemeriksaan teruji di mesin ini (semua hijau); `Depends`/`Recommends` `.deb` terverifikasi di
  metadata paket; `rpm` belum dibangun, dan layar Persiapan belum dilihat di jendela Tauri asli. Dialog pilih folder ekspor belum diuji
  di jendela asli.
- Pembaruan yt-dlp (`ingest/ytdlp_update.rs`): unduh biner mandiri resmi ke `<app data>/bin`,
  verifikasi SHA-256 dari `SHA2-256SUMS` rilis yang sama, uji `--version`, pasang atomik; dipilih
  lebih dulu daripada bawaan paket kecuali `TATTA_YTDLP_BIN` diatur. Hanya atas klik pengguna.
  Terverifikasi: tes dengan server lokal (checksum salah, biner rusak, 404) dan unduhan nyata di
  Linux x86_64 (2026.11.23). Belum: jalur macOS/Windows/aarch64, tombol di jendela Tauri asli,
  impor URL YouTube nyata dengan biner hasil pembaruan.
- Retry Gemini: 6 percobaan, jeda 4/8/16/32/60 dtk, pesan progres tampil di tahap Curate. Belum
  diuji terhadap 503 sungguhan; di free-tier kuota/beban tetap bisa menggagalkan job (pakai resume).

## Alur kerja

- Satu perubahan = satu tujuan. Perbarui PRD bila keputusan produk/arsitektur berubah.
- Jangan commit, push, atau membuka PR kecuali diminta pemilik repo.
- Remote: `git@github.com:dchya24/tatta.git` (SSH), branch `main`. Push lewat HTTPS dengan token
  OAuth tanpa scope `workflow` ditolak karena repo memuat `.github/workflows/`.
- CI (`.github/workflows/ci.yml`): job `check` (3 OS), `ui`, dan `desktop`; hijau di main per
  2026-12-03. Tes yang menyentuh path harus tidak bergantung pada pemisah platform (Windows).
