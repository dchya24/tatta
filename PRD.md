# Product Requirements Document (PRD): Tatta

**Nama Produk:** Tatta  
**Tagline:** *Turn long-form video into high-retention vertical clips with native multimodal AI.*  
**Versi Dokumen:** 1.2 (Lengkap: Arsitektur, Pipeline, Requirements, Roadmap)  
**Status:** Draft untuk MVP Development  
**Arsitektur Utama:** Rust Workspace Monorepo + Tauri v2 (Desktop) + Axum (Web/Cloud, pasca-MVP) + TypeScript/React (Shared UI)  
**Ekosistem Produk:** Takka (Agent Harness), Karta (Email Client), **Tatta (AI Video Clipper)**

---

## 1. Ringkasan Eksekutif & Visi Produk

**Tatta** adalah aplikasi *AI Video Clipping* berkinerja tinggi yang mengotomatiskan proses ekstraksi momen terbaik dari video berdurasi panjang (YouTube *podcast*, wawancara, *livestream*, presentasi) menjadi klip vertikal berdurasi pendek (9:16) yang siap publikasi.

Berbeda dengan *clipper* berbasis *cloud* murni yang lambat dan mahal, Tatta memadukan **Core Engine berbasis Rust** untuk pemrosesan media lokal/server berkecepatan tinggi dengan **Model-Agnostic Multimodal AI** (utamanya Google Gemini; provider lain menyusul pasca-MVP).

### Tujuan Utama (Core Goals)
1. **Desktop-First, Web-Ready:** MVP dirilis sebagai **Aplikasi Desktop** (macOS, Windows, Linux). Versi Web dibangun setelah MVP dengan berbagi *core engine* Rust yang sama.
2. **High-Performance Rust Core:** Seluruh komputasi berat (unduh video, kompresi pra-analisis, transkripsi, *face tracking*, *auto-reframing* 9:16, *rendering*) dieksekusi oleh *crate* Rust secara *multi-threaded* dan hemat memori.
3. **Hybrid Dual-Target Frontend:** Tauri v2 + TypeScript/React memaksimalkan *code sharing* Desktop/Web, sementara *core logic* 100% terisolasi di dalam Rust *crates*.

### Keputusan Scope MVP (Final)
| Keputusan | Pilihan |
| :--- | :--- |
| Provider AI curation | **Gemini saja** (trait tetap generik untuk provider lain) |
| Target platform MVP | **Desktop saja** (Tauri v2). Web/Axum = Fase 2 |
| FFmpeg, ffprobe, yt-dlp | **Subprocess/sidecar** (bukan binding `ffmpeg-next`) |
| Transkripsi | **Whisper lokal (whisper.cpp)** sebagai default, Gemini sebagai fallback (lihat §6.3) |
| Orkestrator | **Pipeline internal Tatta** (state machine bertipe), bukan `takka-core` (lihat §3.1) |

### Non-Goals (MVP)
- Editor video *timeline* penuh (hanya penyesuaian ringan: trim, ganti gaya subtitle, geser crop).
- Publikasi otomatis ke TikTok/Shorts/Reels.
- Versi Web/SaaS, akun pengguna, penagihan.
- Provider OpenAI/Claude (stub trait saja).
- Rasio selain 9:16 (1:1 dan 16:9 menjadi kandidat Fase 2).

---

## 2. Target Pengguna & Persona

| Persona | Karakteristik Utama | Kebutuhan & Pain Points |
| :--- | :--- | :--- |
| **Content Clipper & Agensi** | Mengelola banyak akun TikTok/Shorts/Reels dari sumber *podcast* atau *streamer*. | Memproses puluhan video panjang setiap hari tanpa biaya langganan per menit yang mahal. |
| **Podcaster & Edukator** | Rekaman video 1–2 jam per minggu, ingin mendistribusikan cuplikan. | Akurasi *subtitle* bahasa Indonesia/campuran yang tinggi dan *auto-crop* wajah pembicara tanpa edit manual. |
| **Developer / Power User** | Menyukai kontrol lokal, privasi data, dan BYOK (*Bring Your Own Key*). | Memakai API key Gemini sendiri dengan aplikasi desktop yang ringan dan responsif. |

**Persona utama MVP:** Podcaster/Edukator dan Content Clipper (video 1–2 pembicara, bahasa Indonesia/Inggris).

---

## 3. Keputusan Arsitektur (Architecture Decision Record)

Tatta menerapkan arsitektur empat lapis:

1. **Shared Core (`tatta-core` & `tatta-ai`):** Logika media, orkestrasi FFmpeg, deteksi wajah ONNX, algoritma *silence-snap*, dan klien AI multimodal ditulis dalam Rust murni tanpa ketergantungan pada framework UI atau HTTP server.
2. **Desktop Runtime (`apps/tatta-desktop` — Tauri v2):** Memanggil `tatta-core` melalui **Tauri IPC Commands (`#[tauri::command]`)** dan mengirim progres *real-time* lewat **`tauri::ipc::Channel`**.
3. **Web/Cloud Runtime (`apps/tatta-server` — Axum, Fase 2):** Membungkus `tatta-core` yang sama ke REST/WebSocket API dan worker antrean.
4. **Shared Frontend (`apps/tatta-ui` — TypeScript/React):** Satu *codebase* UI dengan pola *Adapter/Transport Layer*; UI tidak peduli sedang berbicara dengan Tauri IPC atau Axum API.
5. **CLI Dev Harness (`apps/tatta-cli`):** Binary tipis di atas `tatta-core` untuk iterasi cepat dan evaluasi kualitas klip tanpa UI. Ini adalah alat kerja utama M1–M3.

### 3.1 ADR-001: Orkestrator — Internal, bukan `takka-core`

**Konteks.** `takka-core` (v0.5.0, `/Works/Development/self-project/agentic/takka-core`) adalah *library agent loop*: provider chat OpenAI/Anthropic/Z.ai, registry *tool*, planner LLM, memory/konteks, safety (konfirmasi perintah), checkpoint, dan klien MCP.

**Temuan.**
- Pipeline Tatta bersifat **deterministik dan linear** (Ingest → Analyze → Curate → Reframe → Render). Tidak ada keputusan "tool apa selanjutnya" yang perlu diambil LLM. Agent loop menambah latensi, biaya token, dan non-determinisme tanpa nilai.
- Provider `takka-core` berorientasi chat teks. Tidak ada provider Gemini, dan tidak ada dukungan upload video/audio (File API). Kebutuhan inti Tatta ada di sana.
- Memakai `takka-core` memperbesar permukaan dependency dan menyatukan siklus rilis dua produk.

**Keputusan.** `tatta-core::pipeline` dibangun sendiri sebagai state machine bertipe dengan stage eksplisit, event progres, pembatalan (`CancellationToken`), dan checkpoint per-stage ke SQLite agar job bisa *resume*.

**Titik integrasi masa depan (opsional, bukan MVP).** Fitur *agentic* di atas Tatta, misalnya "buat 3 klip lucu dari episode ini lalu ganti gaya subtitle", dapat memakai `takka-core` dengan fungsi `tatta-core` diekspos sebagai *tool*. Karena itu `tatta-core` harus menyediakan API tingkat tinggi yang mudah dibungkus (input/output serializable, tanpa state global). Jika kelak dipakai, `takka-core` cukup menjadi dependency di *crate* terpisah (`tatta-agent`), tidak masuk ke `tatta-core`.

---

## 4. Struktur Cargo Workspace Monorepo

```text
tatta/
├── Cargo.toml                      # Root Cargo Workspace manifest
├── package.json                    # Root pnpm workspace untuk frontend & Tauri CLI
├── models/                         # Model ONNX (blazeface.onnx / yunet.onnx), checksum di manifest
├── crates/
│   ├── tatta-types/                # Shared DTOs, Error types, Event payloads (Serialize/Deserialize)
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── clip.rs             # ClipCandidate, WordTimestamp, CropBox, CropKeyframe
│   │       ├── job.rs              # JobStage, JobStatus, JobProgressEvent
│   │       ├── transcript.rs       # Transcript, Segment, Word
│   │       └── config.rs           # AppConfig, AiProviderConfig, ExportSettings, SubtitleStyle
│   │
│   ├── tatta-ai/                   # Model-Agnostic Multimodal AI Abstraction
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── provider.rs         # Trait ClipCuratorProvider, TranscriptionProvider + ProviderCapabilities
│   │       ├── gemini.rs           # Native Video+Audio+Text (Gemini File API) [MVP]
│   │       ├── openai.rs           # Stub, Fase 2 (Vision+Text + Keyframe Grid)
│   │       ├── claude.rs           # Stub, Fase 2
│   │       ├── prompts.rs          # System prompts & JSON Response Schemas
│   │       └── retry.rs            # Backoff, rate-limit, parsing/validasi respons
│   │
│   ├── tatta-core/                 # Heavy Media Processing & Computer Vision Engine
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── pipeline.rs         # Orkestrator state machine (Ingest→Analyze→Curate→Refine→Reframe→Render)
│   │       ├── ingest/
│   │       │   ├── ytdlp.rs        # Wrapper async yt-dlp + metadata
│   │       │   └── local.rs        # Validasi & inspeksi file lokal (ffprobe)
│   │       ├── media/
│   │       │   ├── ffmpeg.rs       # Runner subprocess: spawn, parse -progress, cancel, resolusi path binary
│   │       │   ├── compress.rs     # Proxy untuk analisis AI (resolusi/FPS rendah, audio mono)
│   │       │   ├── silence.rs      # silencedetect & boundary snapping
│   │       │   └── audio.rs        # Ekstrak WAV 16 kHz mono untuk transkripsi
│   │       ├── transcribe/
│   │       │   ├── whisper.rs      # whisper.cpp sidecar, output word-level JSON
│   │       │   └── align.rs        # Penyelarasan teks → timestamp kata
│   │       ├── vision/
│   │       │   ├── detect.rs       # Inferensi wajah ONNX (crate `ort`)
│   │       │   ├── track.rs        # Tracking antar frame (IoU/Kalman), scene-cut detect
│   │       │   └── speaker.rs      # Pemilihan subjek aktif (audio energy + gerak mulut)
│   │       ├── reframe/
│   │       │   ├── planner.rs      # Jalur crop 9:16 + smoothing (One-Euro/Kalman) + hold
│   │       │   └── filter.rs       # Kompilasi jalur crop menjadi filter FFmpeg (sendcmd/crop expr)
│   │       ├── render/
│   │       │   ├── subtitle.rs     # Generator ASS (karaoke/word-highlight) + font bundel
│   │       │   └── encode.rs       # Encode H.264/AAC, deteksi encoder HW (NVENC/VideoToolbox/VAAPI)
│   │       ├── store/
│   │       │   └── sqlite.rs       # Proyek, job, checkpoint, hasil (rusqlite/sqlx)
│   │       └── secrets.rs          # Penyimpanan API key via OS keychain (crate `keyring`)
│   │
│   └── tatta-testkit/              # Fixture video pendek, fake provider, golden files
│
├── apps/
│   ├── tatta-cli/                  # Dev harness: `tatta clip <file|url> --out dir`
│   ├── tatta-desktop/              # Tauri v2 (src-tauri: commands, channel, sidecar config)
│   ├── tatta-server/               # Axum (Fase 2, belum dibuat di MVP)
│   └── tatta-ui/                   # React + TS (Vite)
│       └── src/
│           ├── transport/          # interface TattaTransport + tauri.ts (+ http.ts Fase 2)
│           ├── features/           # projects, clip-review, settings, export
│           └── components/
└── .github/workflows/              # CI: fmt, clippy, test, build matrix 3 OS
```

---

## 5. Pipeline Pemrosesan

```text
[Ingest] → [Prepare] → [Transcribe] → [Curate (Gemini)] → [Refine] → [Reframe] → [Render] → [Done]
```

| Stage | Input | Proses | Output |
| :--- | :--- | :--- | :--- |
| **Ingest** | URL YouTube atau path file | yt-dlp unduh (format terbaik ≤1080p) atau ffprobe validasi | `SourceVideo` (path, durasi, fps, resolusi, audio track) |
| **Prepare** | `SourceVideo` | Buat proxy analisis (§6.1) dan WAV 16 kHz mono | `proxy.mp4`, `audio.wav` |
| **Transcribe** | `audio.wav` | Whisper lokal, word-level timestamp | `Transcript` |
| **Curate** | proxy + transkrip | Gemini mengembalikan kandidat klip terstruktur (JSON schema) | `Vec<ClipCandidate>` (judul, alasan, skor, start/end kasar) |
| **Refine** | kandidat + audio | *Silence-snap*: geser batas ke jeda ucapan terdekat, jangan memotong kata | Batas final per klip |
| **Reframe** | video sumber, batas klip | Deteksi wajah → tracking → pilih subjek aktif → jalur crop 9:16 yang di-smooth | `CropKeyframe[]` per klip |
| **Render** | semua di atas | FFmpeg: cut + crop + scale 1080×1920 + burn-in subtitle ASS + encode | `clip_N.mp4` |

**Prinsip pipeline**
- Tiap stage menyimpan hasil ke SQLite dan disk. Job yang gagal dilanjutkan dari stage terakhir yang sukses.
- Tiap stage dapat dibatalkan (kill process group untuk subprocess).
- Reframe dan Render berjalan per klip dan paralel dengan batas konkurensi sesuai jumlah core / encoder.
- Progres dipancarkan sebagai `JobProgressEvent { job_id, stage, percent, message, clip_id? }`.

---

## 6. Spesifikasi Teknis Kunci

### 6.1 Proxy Analisis untuk Gemini
- Default: 360p, 1 fps, audio mono 64 kbps. Video panjang diunggah via **Gemini File API**; referensi file dipakai pada request.
- Parameter bersifat konfigurasi (`ProxyProfile`) karena trade-off kualitas visual vs biaya token. **Harus divalidasi pada M1** terhadap batas token konteks, batas ukuran File API, dan harga model terbaru. Jangan menghardcode angka dari PRD ini.
- Video lebih panjang dari batas konteks model dipecah menjadi *chunk* dengan *overlap*, hasil kandidat di-merge dan di-dedup.
- Karena transkrip sudah dikirim sebagai teks, keunggulan video dipakai untuk sinyal visual (ekspresi, gestur, slide, perubahan scene), bukan untuk transkripsi.

### 6.2 Kontrak `ClipCurator` (trait)
```rust
#[async_trait]
pub trait ClipCuratorProvider: Send + Sync {
    fn capabilities(&self) -> ProviderCapabilities; // native_video, native_audio, max_context, ...
    async fn curate(&self, req: CurateRequest, progress: &dyn ProgressSink)
        -> Result<Vec<ClipCandidate>, AiError>;
}
```
Kapabilitas dideklarasikan eksplisit sehingga pipeline dapat memilih strategi (kirim video native vs *keyframe grid* + transkrip) saat provider lain ditambahkan. Respons divalidasi terhadap JSON schema dan di-*clamp* ke durasi video. Respons invalid memicu retry dengan pesan koreksi (maksimal N kali).

### 6.3 Transkripsi (Keputusan & Alasan)
**Masalah:** subtitle membutuhkan timestamp per kata yang presisi. Timestamp dari LLM umumnya melenceng dan tidak konsisten. Subtitle yang meleset langsung terlihat oleh penonton.

**Keputusan:** default **whisper.cpp lokal** sebagai sidecar (konsisten dengan keputusan subprocess), model `large-v3-turbo` terkuantisasi untuk bahasa Indonesia/campuran, dengan `--output-json-full` / word timestamps dan VAD untuk menghindari halusinasi pada keheningan.
- Dipilih karena: gratis per menit (selaras dengan nilai jual Tatta), privasi, timestamp kata andal, dan dukungan bahasa Indonesia yang baik.
- Kelemahan: lambat di CPU untuk video 1–2 jam. Mitigasi: deteksi GPU (CUDA/Metal/Vulkan) dan tawarkan pilihan model (`small`/`medium`/`large-v3-turbo`) dengan estimasi waktu di UI.
- **Fallback:** `GeminiTranscription` (lewat trait `TranscriptionProvider`) bila pengguna tidak ingin mengunduh model, dengan peringatan akurasi timestamp lebih rendah dan opsi *forced alignment* di `align.rs`.
- **Dev:** sediakan `FakeTranscription` di `tatta-testkit` untuk tes deterministik.

### 6.4 Face Tracking & Reframing
- Detektor: model wajah ringan via `ort` (ONNX Runtime). Model pendek-jarak seperti BlazeFace kurang andal untuk wajah kecil/jauh pada podcast wide shot. **Bandingkan dengan YuNet/SCRFD pada M3** dan pilih berdasarkan evaluasi pada sampel nyata.
- Sampling deteksi 5–10 fps, tracking antar sampel (IoU + Kalman), deteksi *scene cut* untuk mereset tracker.
- **Subjek aktif (2+ pembicara):** kombinasi energi audio dan gerak area mulut; jika tidak ada sinyal yang jelas, tahan pada subjek terakhir (*hold*) dan hindari perpindahan cepat.
- **Smoothing:** filter One-Euro/Kalman pada pusat crop, batas kecepatan pan, dan *dead zone* agar kamera tidak bergetar.
- **Fallback:** jika tidak ada wajah, crop tengah atau mode *blur-background fit* (video asli di tengah di atas latar blur).
- Jalur crop dikompilasi menjadi ekspresi filter FFmpeg (atau segmen `crop` per scene) sehingga render tetap satu pass.

### 6.5 Subtitle
- Dihasilkan sebagai file **ASS** dengan *word-highlight* (karaoke), dibakar ke video via libass di FFmpeg.
- Font dibundel (lisensi OFL) agar render konsisten lintas OS. Gaya (font, ukuran, warna, posisi, stroke) bisa dikonfigurasi lewat `SubtitleStyle` dan preset.
- Safe area 9:16: hindari area UI platform (bagian bawah dan sisi kanan).

### 6.6 FFmpeg / yt-dlp sebagai Subprocess
- Binary dibundel sebagai **Tauri sidecar** per platform/arsitektur; opsi memakai binary sistem bila ditemukan di PATH (pengaturan lanjutan).
- **Lisensi:** gunakan build FFmpeg LGPL bila memungkinkan (tanpa x264/GPL) dan encoder hardware; bila memerlukan libx264, dokumentasikan konsekuensi GPL dan sertakan atribusi/sumber. Validasi sebelum rilis publik.
- `media/ffmpeg.rs` menyediakan: pembangunan argumen bertipe, parsing `-progress pipe:1`, pembatalan (kill process group), penangkapan stderr untuk diagnosis, dan batas waktu.
- yt-dlp: pengecekan versi saat startup dan tombol/otomatis *update* (sering rusak karena perubahan YouTube). Gagal unduh harus berupa error yang bisa dipulihkan, bukan crash.
- **Catatan hukum/ToS:** unduhan YouTube dilakukan di mesin pengguna atas tanggung jawab pengguna. Tampilkan pernyataan hak cipta saat pertama kali. Ini menjadi alasan tambahan menunda versi SaaS.

### 6.7 Penyimpanan, Secret, dan Konfigurasi
- **SQLite** untuk proyek, job, checkpoint, dan klip. Media di direktori data aplikasi, dengan kebijakan pembersihan cache.
- **API key** disimpan di OS keychain (`keyring`), tidak pernah di file konfigurasi atau log. Log melakukan *redact* pada key dan URL bertanda tangan.
- Konfigurasi non-rahasia di file JSON/TOML.

---

## 7. Functional Requirements

Prioritas: **P0** = wajib MVP, **P1** = diinginkan MVP, **P2** = pasca-MVP.
Status (per 2026-12-03): ✅ ada dan teruji sebatas yang dicatat · 🚧 kode ada, verifikasi belum lengkap · ⬜ belum dikerjakan. Rincian yang belum diverifikasi ada di [AGENTS.md](AGENTS.md).

| ID | Requirement | Prioritas | Status |
| :--- | :--- | :--- | :--- |
| F-01 | Impor video dari file lokal (mp4, mov, mkv, webm) dengan validasi dan metadata | P0 | ✅ |
| F-02 | Impor dari URL YouTube via yt-dlp dengan progres unduhan | P0 | ✅ CLI dan desktop (yt-dlp dibundel, bisa diperbarui) |
| F-03 | Pengaturan BYOK Gemini (simpan di keychain, tombol uji koneksi) | P0 | ✅ desktop |
| F-04 | Transkripsi dengan timestamp kata (Whisper lokal) | P0 | ✅ diuji 1 trailer EN |
| F-05 | Kurasi klip oleh Gemini: N kandidat dengan judul, alasan, skor virality, rentang waktu | P0 | ✅ diuji nyata |
| F-06 | Parameter kurasi: jumlah klip, durasi min/maks (default 20–90 dtk), bahasa, instruksi bebas | P0 | ✅ |
| F-07 | Silence-snap batas klip agar tidak memotong kata/kalimat | P0 | ✅ |
| F-08 | Auto-reframe 9:16 dengan face tracking dan smoothing | P0 | 🚧 kode; belum diuji footage nyata, belum aktif di desktop |
| F-09 | Burn-in subtitle word-highlight dengan beberapa preset gaya | P0 | ✅ |
| F-10 | Render ke MP4 1080×1920 (H.264/AAC) dengan encoder HW bila tersedia | P0 | ✅ |
| F-11 | Halaman review klip: pratinjau, setujui/tolak, trim in/out, edit teks subtitle | P0 | 🚧 pratinjau, setujui/tolak diuji di jendela asli; sunting subtitle + render ulang juga diuji; trim belum |
| F-12 | Progres real-time per stage, pembatalan, dan *resume* job | P0 | ✅ resume lewat CLI dan desktop |
| F-13 | Riwayat proyek (SQLite) dan buka ulang hasil | P1 | ✅ desktop, diuji di jendela asli (daftar dari folder proyek, bukan query SQLite) |
| F-14 | Mode *blur-background fit* sebagai alternatif crop | P1 | ✅ default di desktop |
| F-15 | Geser manual crop pada pratinjau (override jalur otomatis) | P1 | ⬜ |
| F-16 | Ekspor batch + penamaan file dari judul klip | P1 | ✅ desktop, diuji di jendela asli (salin klip disetujui ke folder pilihan) |
| F-17 | Estimasi biaya token Gemini sebelum job dijalankan | P1 | ⬜ (ditunda) |
| F-18 | Provider OpenAI/Claude (Vision + keyframe grid) | P2 | ⬜ |
| F-19 | Versi Web (Axum + antrean + storage objek + auth) | P2 | ⬜ |
| F-20 | Rasio 1:1 dan 16:9, intro/outro, watermark | P2 | ⬜ |

### Backlog (di luar MVP, tanpa nomor F)

- Peringatan di form impor bila video sumber ber-fps sangat rendah (mis. di bawah ~10 fps) atau
  beresolusi sangat kecil. Kasus nyata: memilih `proxy.mp4` (360p, 1 fps) sebagai sumber
  menghasilkan klip 1 fps (2026-12-03). Pipeline sengaja merender dari sumber apa pun yang dipilih.

---

## 8. Non-Functional Requirements

| Area | Target |
| :--- | :--- |
| **Performa** | Video 60 menit 1080p diproses end-to-end (3 klip) dalam ≤ 15 menit pada laptop modern dengan encoder HW dan GPU/CPU kuat; progres tampil dalam ≤ 1 detik setelah dimulai. Angka final ditetapkan setelah benchmark M1–M3. Catatan pengukuran awal: whisper.cpp `large-v3-turbo-q5_0` di CPU 12 thread ≈ 1x realtime (160 dtk audio ≈ 175 dtk), sehingga target 15 menit untuk video 60 menit tidak tercapai tanpa GPU, model lebih kecil, atau VAD. |
| **Memori** | Tidak memuat video penuh ke RAM; seluruh media dialirkan via file dan pipe. Puncak RAM aplikasi ≤ 2 GB di luar proses sidecar. |
| **Ketahanan** | Job resumable; crash tidak merusak proyek (SQLite WAL, tulis atomik). Subprocess yatim dibersihkan saat aplikasi keluar. |
| **Privasi** | Media tidak meninggalkan perangkat kecuali proxy yang diunggah ke Gemini atas pengaturan pengguna. Tidak ada telemetri tanpa persetujuan eksplisit. |
| **Keamanan** | API key di keychain, argumen subprocess tidak lewat shell (hindari injeksi dari URL/nama file), validasi URL, CSP ketat di webview, capability Tauri minimal. |
| **Portabilitas** | macOS (Apple Silicon + Intel), Windows 10+, Linux (x86_64). CI membangun ketiganya. |
| **Aksesibilitas** | UI dapat dioperasikan dengan keyboard, kontras memadai, tema terang/gelap. |
| **Observability** | `tracing` terstruktur ke file log berotasi, tombol "ekspor log diagnostik" (dengan redaksi secret). |
| **Lokalisasi** | UI awal Bahasa Indonesia dan Inggris. |

---

## 9. UX Utama (Alur Desktop)

1. **Home / Proyek:** daftar proyek, tombol "Video baru" (drop file atau tempel URL).
2. **Setup Job:** pilih jumlah klip, durasi, bahasa, gaya subtitle, mode reframe; tampil estimasi waktu dan biaya.
3. **Progress:** stepper stage dengan persentase, log ringkas, tombol batal.
4. **Review Klip:** grid kandidat berurut skor. Pratinjau 9:16, edit trim dan subtitle, setujui/tolak.
5. **Ekspor:** pilih folder, render klip terpilih, buka folder hasil.
6. **Pengaturan:** API key, model Whisper, encoder, lokasi cache, update yt-dlp, bahasa UI.

---

## 10. Metrik Keberhasilan MVP

| Metrik | Target |
| :--- | :--- |
| Tingkat klip diterima tanpa edit manual (dari 10 video uji) | ≥ 60% |
| Word Error Rate transkripsi pada set uji Indonesia/campuran | ≤ 15% |
| Offset rata-rata timestamp subtitle | ≤ 100 ms |
| Subjek tetap ada dalam frame crop (video 1–2 pembicara) | ≥ 95% frame |
| Job selesai tanpa error (video uji beragam) | ≥ 95% |
| Waktu proses relatif durasi video (60 menit, 3 klip) | ≤ 0,25× realtime |

Set uji dikurasi di `tatta-testkit` dan dijalankan lewat `tatta-cli` sebagai evaluasi berulang.

---

## 11. Roadmap & Milestone

| Fase | Isi | Kriteria selesai | Status (2026-12-03): ✅ kriteria terpenuhi · 🚧 fungsi jalan, kriteria belum |
| :--- | :--- | :--- | :--- |
| **M0** Scaffold | Workspace Cargo + pnpm, `tatta-types`, `tatta-testkit`, CI 3 OS, lint/format | `cargo check`/`clippy`/`test` hijau di CI | ✅ |
| **M1** Vertical slice (CLI) | file lokal → ffprobe → proxy → Gemini File API → `ClipCandidate` JSON → potong 16:9 dengan FFmpeg | 1 video nyata menghasilkan klip layak tonton; angka token/biaya terukur | 🚧 fungsi jalan; kriteria belum: angka token/biaya belum terukur |
| **M2** Transkrip & Subtitle | Whisper sidecar, silence-snap, ASS word-highlight, burn-in | WER dan offset memenuhi target pada set uji | 🚧 fungsi jalan; kriteria belum: WER dan offset belum diukur |
| **M3** Reframe | Detektor wajah, tracking, subjek aktif, smoothing, fallback blur | Target frame-in-crop tercapai pada podcast 2 orang | 🚧 kode ada; belum diuji footage nyata |
| **M4** Desktop UI | Tauri + React, transport adapter, Channel progres, review klip, SQLite, resume | Alur end-to-end di 3 OS | 🚧 fungsi jalan di Linux; kriteria belum: macOS/Windows belum diuji |
| **M5** Ingest YouTube | yt-dlp sidecar, update mechanism | URL YouTube berjalan end-to-end | ✅ URL YouTube berjalan di desktop Linux (dikonfirmasi pengguna) |
| **M6** Hardening & Rilis Beta | Bundling sidecar, signing, auto-update, lisensi, dokumentasi | Installer 3 OS lolos uji manual | 🚧 `.deb` Linux saja |
| **Fase 2** | Provider OpenAI/Claude, Axum/Web, rasio lain, fitur agentic opsional (§3.1) | — | ⬜ |

---

## 12. Risiko & Mitigasi

| Risiko | Dampak | Mitigasi |
| :--- | :--- | :--- |
| Kualitas kurasi Gemini tidak konsisten | Klip tidak menarik | Prompt + schema terstruktur, skor eksplisit, evaluasi di CLI sebelum UI, parameter bebas dari pengguna |
| Biaya/batas token video panjang | Job gagal atau mahal | `ProxyProfile` konfigurasi, chunking dengan overlap, estimasi biaya (F-17) |
| Whisper lambat tanpa GPU | UX buruk | Pilihan ukuran model, estimasi waktu, fallback Gemini |
| Subtitle bahasa campuran kurang akurat | Persepsi kualitas turun | Edit teks di review (F-11), pilihan bahasa, evaluasi WER |
| Crop salah subjek / bergetar | Klip tidak layak | Smoothing, hold, mode blur-fit, override manual (F-15) |
| yt-dlp rusak / pembatasan YouTube | Ingest gagal | Update mechanism, impor file lokal tetap jalan, pesan error jelas |
| Lisensi FFmpeg (GPL) pada distribusi | Kewajiban hukum | Build LGPL + encoder HW, audit lisensi sebelum beta |
| Ukuran installer besar (FFmpeg, yt-dlp, model) | Friksi unduhan | Model Whisper/ONNX diunduh saat pertama dipakai dengan checksum |
| Perbedaan perilaku FFmpeg lintas OS/versi | Bug sulit dilacak | Pin versi binary, golden test render di CI |
| Ketergantungan pada satu provider (Gemini) | Lock-in | Trait + kapabilitas, stub provider lain, fake provider untuk tes |

---

## 13. Pertanyaan Terbuka

1. Model Gemini default (kecepatan vs kualitas) dan kebijakan fallback model.
2. Pilihan final detektor wajah (BlazeFace vs YuNet vs SCRFD) setelah evaluasi M3.
3. Skema distribusi dan lisensi aplikasi (gratis BYOK, berbayar, atau open core).
4. Apakah fitur agentic (§3.1) menjadi bagian roadmap publik atau tetap eksperimen internal.
