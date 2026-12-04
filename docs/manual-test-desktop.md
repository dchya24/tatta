# Uji manual desktop (Linux, jendela Tauri asli)

Cakupan: fitur yang belum pernah dicoba di jendela asli: layar Persiapan, batalkan job, trim,
sunting subtitle, render ulang. Jalankan dari checkout (`pnpm check:ui` dulu agar UI ter-build),
lalu mulai aplikasi desktop. Catat hasil per baris: ✅ / ❌ + catatan.

Prasyarat: API key Gemini tersimpan di Settings; satu video uji pendek (1–3 menit, ada ucapan).

## A. Layar Persiapan
| # | Langkah | Yang diharapkan | Hasil |
|---|---------|-----------------|-------|
| A1 | Buka layar Persiapan | Daftar cek: ffmpeg+libx264+libass, keychain, plugin GStreamer, whisper, yt-dlp; semua hijau di mesin ini | |
| A2 | Klik "Periksa ulang" | Tampilan menyegarkan tanpa error, tombol nonaktif selama proses | |
| A3 | Ubah PATH sementara agar ffmpeg tak ditemukan, buka ulang | Cek ffmpeg merah + perintah pemasangan per distro; tombol salin menyalin ke clipboard | |
| A4 | Job baru saat cek merah | Job dicegah/diarahkan ke Persiapan dengan pesan jelas | |

## B. Batalkan job
| # | Langkah | Yang diharapkan | Hasil |
|---|---------|-----------------|-------|
| B1 | Mulai job, saat tahap Transcribe klik "Batalkan" | Tombol nonaktif ("membatalkan"), lalu layar "dibatalkan" | |
| B2 | Cek proses sisa: `pgrep -a 'whisper|ffmpeg'` | Tidak ada subprocess yatim | |
| B3 | Klik "Lanjutkan" pada job dibatalkan | Melanjutkan dari checkpoint, tidak mengulang tahap selesai | |
| B4 | Batalkan saat tahap Curate (upload/Gemini) | Batal bersih, tidak ada file sementara tertinggal di folder project | |
| B5 | Batalkan saat tahap Render | Klip parsial tidak muncul sebagai klip valid | |

## C. Trim (Review → kartu klip)
| # | Langkah | Yang diharapkan | Hasil |
|---|---------|-----------------|-------|
| C1 | Tombol geser mulai/akhir (−1, −0,1, +0,1, +1 dtk) | Nilai berubah sesuai langkah; "Render ulang" aktif | |
| C2 | Geser mulai melewati akhir / akhir melewati durasi sumber | Pesan masalah tampil, "Render ulang" nonaktif | |
| C3 | Geser lalu "Kembalikan asli" | Nilai kembali ke start/end awal | |
| C4 | Durasi sangat pendek / sangat panjang | Validasi sesuai aturan `draftProblem` | |

## D. Sunting subtitle
| # | Langkah | Yang diharapkan | Hasil |
|---|---------|-----------------|-------|
| D1 | Ubah teks satu baris | "Render ulang" aktif | |
| D2 | Kosongkan satu baris | Perilaku sesuai aturan (ditolak atau baris dibuang); tidak crash | |
| D3 | Teks dengan karakter khusus: `'`, `:`, `\`, `%`, emoji, kalimat Indonesia dengan tanda baca | Subtitle terbakar benar di video, tidak merusak filter ffmpeg/libass | |
| D4 | Klip tanpa transkrip | Bagian sunting subtitle tersembunyi/nonaktif | |

## E. Render ulang
| # | Langkah | Yang diharapkan | Hasil |
|---|---------|-----------------|-------|
| E1 | Setelah trim+sunting klik "Render ulang" | Progres tampil (`pesan (n%)`), semua tombol kartu nonaktif selama render | |
| E2 | Selesai | Draft ter-reset, versi pratinjau naik: "Muat pratinjau" menampilkan video baru (bukan cache lama) | |
| E3 | Durasi & subtitle video baru sesuai hasil sunting | Cocok dengan draft | |
| E4 | Status setujui/tolak sebelum render | Tetap bertahan setelah render | |
| E5 | Render ulang gagal (mis. hapus ffmpeg dari PATH di tengah jalan) | Pesan error terbaca; draft tidak hilang; bisa coba lagi | |
| E6 | Render ulang lalu "Ekspor klip disetujui" | File ekspor memakai versi terbaru | |

## Format laporan bug
Langkah, hasil nyata vs harapan, isi log terminal Tauri, dan (bila ada) isi `projects/<id>/`.
