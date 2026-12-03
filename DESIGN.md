# DESIGN.md

Panduan desain **Tatta**: logo dan antarmuka aplikasi desktop. Dokumen ini mencatat keputusan visual
dan alasannya. Sumber kebenaran token adalah [styles.css](apps/tatta-ui/src/styles.css); bila
dokumen dan CSS berbeda, perbarui salah satunya dalam perubahan yang sama. Perilaku dan alur
(bukan tampilan) ada di PRD §9; spesifikasi produk di [PRD.md](PRD.md).

Status: ✅ sudah berlaku di kode · 🟡 diusulkan, menunggu keputusan · ⬜ belum ada.

## 1. Prinsip

1. **Tenang dan fungsional.** Tatta alat kerja: pengguna menunggu proses panjang lalu menilai klip.
   Tampilan tidak boleh bersaing dengan video; permukaan netral, satu warna aksen.
2. **Progres selalu terlihat.** Setiap proses lama menampilkan tahap, persen, dan pesan (termasuk
   saat menunggu ulang Gemini). Tidak ada layar diam.
3. **Bisa dipercaya saat gagal.** Galat menyebut apa yang terjadi dan apa yang bisa dilakukan
   (lanjutkan, periksa ulang, perbarui yt-dlp), bukan kode mentah.
4. **Mengikuti sistem.** Terang/gelap mengikuti `prefers-color-scheme`; tidak ada tombol tema.
5. **Tanpa ketergantungan visual.** Font sistem, tanpa gambar atau ikon pihak ketiga, supaya
   aplikasi offline-first dan ringan dibundel.

## 2. Logo

Status: 🟡 **konsep A ("Breakout") diusulkan**; konsep B (huruf T) dan C (linimasa) ada di
`brand/concepts/` sebagai pembanding. Bagian ini berlaku penuh setelah konsep dipilih.

**Gagasan.** Klip vertikal 9:16 berwarna putih dengan tombol putar keluar dari bingkai lebar 16:9:
video panjang menjadi klip pendek. Satu bentuk, satu cerita.

**Konstruksi (kanvas 512, sumber: `brand/concepts/a-breakout.svg`).**

| Elemen | Nilai |
| :--- | :--- |
| Latar ikon | persegi `rx 112`, gradien diagonal `#7c9bff` → `#2447c9` |
| Bingkai lebar | 376×212, `rx 30`, garis putih 16 px, opasitas 50%, tanpa isi |
| Klip vertikal | 144×296 (≈ 9:16), `rx 30`, putih penuh; menembus bingkai atas dan bawah |
| Tombol putar | segitiga `#2447c9` bergaris tepi bulat, di tengah klip |

**Aturan pakai.**

- Ikon aplikasi memakai latar gradien; di tempat lain gunakan *mark* saja (bingkai + klip) pada
  latar polos, putih di atas gelap atau `#2447c9` di atas terang.
- Ruang aman minimal setengah lebar klip di semua sisi. Ukuran minimum: 24 px (mark), 32 px (ikon).
  Pada 64 px konsep A masih terbaca jelas (diperiksa di pratinjau).
- Jangan: memutar atau memiringkan, mengubah rasio klip dari 9:16, mengganti warna di luar palet,
  menambah bayangan atau efek, menaruh di atas foto ramai tanpa latar.
- Kontras: putih di atas ujung terang gradien (`#7c9bff`) hanya 2,63:1. Itu masih terbaca sebagai
  bentuk grafis besar, tetapi jangan memakai gradien itu sebagai latar untuk teks putih.
- Wordmark "Tatta": ⬜ belum dibuat. Sementara, teks `Tatta` di header memakai bobot 700, 18 px.
- Ikon aplikasi Tauri saat ini ⬜ sementara (`apps/tatta-desktop/src-tauri/icons`, berkas kecil
  bawaan scaffold); diganti setelah logo dipilih.

## 3. Warna ✅

Semua warna adalah token CSS (`:root`); dilarang menulis heks langsung di komponen. Kontras dihitung
dengan rumus WCAG 2.x pada nilai di bawah.

| Token | Terang | Gelap | Dipakai untuk |
| :--- | :--- | :--- | :--- |
| `--bg` | `#f6f6f4` | `#141415` | latar halaman, trek progres, area pratinjau |
| `--surface` | `#ffffff` | `#1d1d1f` | kartu, input, tombol |
| `--text` | `#1b1b1a` | `#ececea` | teks utama |
| `--muted` | `#6b6b66` | `#9a9a94` | teks sekunder, tahap belum berjalan |
| `--border` | `#dcdcd6` | `#35353a` | garis tepi dekoratif |
| `--accent` | `#2f5bea` | `#7c9bff` | aksi utama, fokus, progres, pilihan aktif |
| `--accent-contrast` | `#ffffff` | `#0e1220` | teks di atas `--accent` |
| `--ok` | `#1d7a46` | `#5ccf8f` | berhasil, klip disetujui |
| `--warn` | `#8a5a00` | `#e0b34a` | peringatan, komponen opsional kurang |
| `--error` / `--danger` | `#b3261e` | `#ff8a80` | galat, tolak, hapus |

**Kontras terukur (terang / gelap).** `--text` pada surface 17,2 / 14,2. `--muted` pada surface
5,4 / 6,0. `--accent` pada surface 5,5 / 6,4. `--accent-contrast` pada `--accent` 5,5 / 7,1.
`--ok` 5,4 / 8,6. `--warn` 5,9 / 8,6. `--error` 6,5 / 7,4. Semua teks di atas ≥ 4,5:1.

**Aturan.**

- `--accent` hanya untuk satu hal utama per layar (tombol `primary`, progres, fokus). Jangan dipakai
  untuk dekorasi.
- Warna tidak boleh menjadi satu-satunya penanda: status selalu disertai simbol atau teks
  (✓ ✕ ! di pemeriksaan sistem, "Setujui"/"Tolak" pada klip, persen pada progres).
- Merah (`--error`/`--danger`) untuk galat dan tindakan merusak; kuning (`--warn`) untuk
  "opsional, ada dampak"; hijau untuk selesai atau disetujui.

## 4. Tipografi ✅

Font sistem: `system-ui, -apple-system, "Segoe UI", Roboto, sans-serif`. Tanpa font kustom
(alasan: ukuran bundel, lisensi, dan konsistensi dengan OS).

| Peran | Ukuran | Bobot |
| :--- | :--- | :--- |
| Isi | 15 px / 1,5 | 400 |
| Judul layar (`h1`) dan kartu kedua di layar yang sama (`.card h2`) | 20 px | 700 (bawaan) |
| Judul klip (`h2` di kartu klip) | 17 px | 700 (bawaan) |
| Label, legenda | 14 px | 600 |
| Chip, catatan kecil | 12,5 px | 400 |
| Path berkas | 12 px, `--muted` | 400 |
| Merek di header | 18 px | 700 |

Satu `h1` per layar; kartu tambahan pada layar yang sama memakai `h2` (mis. Pemeriksaan sistem di
Pengaturan: `<SystemCheckCard level={2} />`). Teks bantu memakai `.muted`, bukan ukuran lebih kecil dari 12 px.

## 5. Bentuk dan jarak ✅

- **Radius:** kartu `10px` (`--radius`), kontrol dan hasil `8px`, chip dan bar progres `999px`.
- **Garis tepi:** 1 px `--border`. Kartu klip punya garis kiri 4 px sebagai penanda status
  (hijau disetujui, merah ditolak; netral belum diputuskan).
- **Padding kartu:** 24 px (kartu klip 18/20 px). Celah antarelemen 8 / 12 / 16 px.
- **Lebar konten:** maksimum 640 px, di tengah, gutter 16 px. Jendela minimum 720×520
  (`tauri.conf.json`); layout di bawah itu belum dirancang.
- **Fokus:** semua kontrol interaktif memakai `:focus-visible` dengan garis 2 px `--accent`,
  offset 1 px. Jangan dihapus.

## 6. Komponen ✅

| Komponen | Pola |
| :--- | :--- |
| Tombol | Default: permukaan + garis tepi. `primary`: isi `--accent`, satu per kelompok aksi. `danger`: teks `--danger`; `danger--on`: terisi (keputusan "Tolak" aktif). Nonaktif: opasitas 55%. |
| Tab | `Klip`, `Riwayat`, `Pengaturan`; tab aktif punya garis tepi dan permukaan. Semua tab tetap terpasang agar job yang berjalan tidak hilang. |
| Segmented | Pilihan sumber (file/URL); segmen aktif terisi `--accent`. |
| Chip | Status ringkas (skor, status alat); varian `--ok`. |
| Progres | Bar 10 px + daftar tahap (○ belum, ● berjalan, ✓ selesai) + pesan; `role="progressbar"`, pesan `aria-live="polite"`. |
| Kartu klip | Judul, skor, pratinjau 9:16 (dimuat saat diminta), alasan, Setujui/Tolak, editor lipat untuk batas dan subtitle. |
| Umpan balik | `.feedback--ok/--error/--info`; galat memakai `role="alert"`, status `role="status"`. |
| Pemeriksaan sistem | Daftar ✓ ✕ ! dengan dampak, perintah pemasangan yang bisa disalin, tombol "Periksa ulang". |
| Layar penghalang | Bila syarat wajib belum ada (layar Persiapan), form disembunyikan; opsional tidak pernah memblokir. |

## 7. Teks dan nada

- Bahasa Indonesia, kalimat pendek. Sapaan "Anda" hanya bila perlu menegaskan tindakan pengguna.
- Tombol berupa kata kerja: "Mulai", "Tinjau klip", "Ekspor yang disetujui", "Perbarui yt-dlp".
- Galat: *apa yang terjadi* lalu *apa yang bisa dilakukan*. Contoh: "Impor URL gagal. yt-dlp
  mungkin usang… perbarui di Pengaturan, lalu coba lagi."
- Jangan membocorkan rahasia atau URL berparameter di pesan (lihat AGENTS.md, keamanan).
- Istilah: **klip** (hasil), **proyek** (satu video sumber dan semua klipnya), **job** (proses
  yang sedang berjalan). Pakai "memproses" di antarmuka; "job" hanya di label teknis.

## 8. Aksesibilitas

Sudah: teks ≥ 4,5:1, fokus terlihat (`:focus-visible`), `aria-live` untuk progres dan
`role="alert"` untuk galat. Pedoman: setiap input punya label; semua fungsi bisa dijalankan dengan
keyboard; jangan menambah gerak selain transisi bar progres (0,25 dtk). Kepatuhan label dan
keyboard belum diaudit.

## 9. Utang desain (jujur, belum diselesaikan)

- ⬜ Garis tepi kontrol 1,38:1, di bawah 3:1 yang disarankan WCAG 1.4.11 untuk batas komponen.
- ⬜ `.chip--warn` masih memakai warna `--error`, bukan `--warn` (dibiarkan agar tampilan chip alat
  tidak berubah diam-diam).
- ⬜ Tidak ada penanganan `prefers-reduced-motion` (hanya satu transisi kecil, risiko rendah).
- ⬜ Audit aksesibilitas menyeluruh (label input, urutan fokus, ukuran target klik) belum dilakukan.
- ⬜ Layout di bawah 720 px dan tampilan Web (Fase 2) belum dirancang.
- ⬜ Wordmark dan ikon aplikasi final menunggu keputusan logo (§2).
- ⬜ Belum ada `EXPERIENCE.md` untuk alur dan perilaku lintas layar (sementara: PRD §9).
