//! Baris subtitle untuk ditampilkan dan disunting di UI (PRD F-11).
//!
//! Pengelompokan memakai logika yang sama dengan pembakar ASS, jadi satu `CaptionLine` = satu
//! baris yang tampil di video. Penyuntingan hanya mengubah teks; waktu kata dipertahankan.

use tatta_types::{TattaError, TattaResult, WordTimestamp};

use super::subtitle::{clean, clip_words, group_words};

const MAX_LINE_WORDS: usize = 40;
const MAX_LINE_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionLine {
    /// Waktu absolut (ms dari awal video sumber).
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Rentang kata di `words` yang membentuk baris ini: `[first_word, first_word + word_count)`.
    pub first_word: usize,
    pub word_count: usize,
}

/// Baris subtitle untuk klip `[clip_start_ms, clip_end_ms)`.
pub fn caption_lines(
    words: &[WordTimestamp],
    clip_start_ms: u64,
    clip_end_ms: u64,
) -> Vec<CaptionLine> {
    let (idx, rel) = clip_words(words, clip_start_ms, clip_end_ms);
    let mut lines = Vec::new();
    let mut cursor = 0;
    for g in group_words(&rel) {
        let first = idx[cursor];
        let last = idx[cursor + g.len() - 1];
        cursor += g.len();
        lines.push(CaptionLine {
            start_ms: g[0].start_ms + clip_start_ms,
            end_ms: g[g.len() - 1].end_ms + clip_start_ms,
            text: g
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            first_word: first,
            word_count: last + 1 - first,
        });
    }
    lines
}

/// Mengganti teks kata-kata `[first, first + count)` dengan `new_text` dan mengembalikan daftar
/// kata baru. Jumlah kata sama: waktu tiap kata dipertahankan. Jumlah berbeda: kata baru
/// membagi rentang waktu baris sebanding panjang hurufnya. Teks kosong menghapus baris.
pub fn replace_words_text(
    words: &[WordTimestamp],
    first: usize,
    count: usize,
    new_text: &str,
) -> TattaResult<Vec<WordTimestamp>> {
    if count == 0 || first.checked_add(count).is_none_or(|e| e > words.len()) {
        return Err(TattaError::InvalidInput(
            "rentang baris subtitle tidak valid".into(),
        ));
    }
    let tokens: Vec<String> = clean(new_text)
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if tokens.len() > MAX_LINE_WORDS || new_text.chars().count() > MAX_LINE_CHARS {
        return Err(TattaError::InvalidInput(format!(
            "baris subtitle maksimal {MAX_LINE_WORDS} kata / {MAX_LINE_CHARS} karakter"
        )));
    }

    let mut out = words.to_vec();
    let range = first..first + count;
    if tokens.len() == count {
        for (w, t) in out[range].iter_mut().zip(tokens) {
            w.text = t;
        }
        return Ok(out);
    }
    let (start, end) = (words[first].start_ms, words[first + count - 1].end_ms);
    // Setiap kata butuh minimal 1 ms agar tidak berdurasi nol.
    let span = end.saturating_sub(start).max(tokens.len() as u64);
    let weights: Vec<u64> = tokens
        .iter()
        .map(|t| t.chars().count().max(1) as u64)
        .collect();
    let total: u64 = weights.iter().sum();
    let mut acc = 0;
    let mut cursor = start;
    let replacement: Vec<WordTimestamp> = tokens
        .into_iter()
        .zip(&weights)
        .map(|(text, w)| {
            acc += w;
            let to = (start + span * acc / total).max(cursor + 1);
            let word = WordTimestamp {
                text,
                start_ms: cursor,
                end_ms: to,
            };
            cursor = to;
            word
        })
        .collect();
    out.splice(range, replacement);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::subtitle::{AssOptions, build_ass};
    use tatta_types::SubtitleStyle;

    fn w(text: &str, start_ms: u64, end_ms: u64) -> WordTimestamp {
        WordTimestamp {
            text: text.into(),
            start_ms,
            end_ms,
        }
    }

    fn sample() -> Vec<WordTimestamp> {
        vec![
            w("Halo", 1000, 1400),
            w("semua", 1400, 1900),
            w("selamat", 1900, 2400),
            w("datang.", 2400, 3000),
            w("Hari", 4000, 4400),
            w("ini", 4400, 4700),
            w("kita", 4700, 5000),
            w("belajar", 5000, 5600),
            w("Rust", 5600, 6000),
        ]
    }

    #[test]
    fn caption_lines_match_the_burned_in_lines() {
        let words = sample();
        let lines = caption_lines(&words, 0, 10_000);
        let ass = build_ass(
            &words,
            0,
            10_000,
            &AssOptions {
                play_w: 1080,
                play_h: 1920,
                style: SubtitleStyle::default(),
            },
        );
        let dialogues = ass.lines().filter(|l| l.starts_with("Dialogue:")).count();
        assert_eq!(lines.len(), dialogues, "{lines:?}\n{ass}");
        // Kalimat pertama berakhir di titik; kalimat kedua pecah per 4 kata.
        assert_eq!(lines[0].text, "Halo semua selamat datang.");
        assert_eq!((lines[0].first_word, lines[0].word_count), (0, 4));
        assert_eq!(lines[1].text, "Hari ini kita belajar");
        assert_eq!(lines[2].text, "Rust");
        assert_eq!((lines[2].first_word, lines[2].word_count), (8, 1));
        // Waktu absolut.
        assert_eq!((lines[0].start_ms, lines[0].end_ms), (1000, 3000));
    }

    #[test]
    fn caption_lines_respect_clip_window_and_skip_blank_words() {
        let mut words = sample();
        words.insert(4, w("   ", 3000, 3500)); // kata kosong dibuang
        // "belajar" mulai tepat di 5000 ms, jadi di luar jendela [3800, 5000).
        let lines = caption_lines(&words, 3800, 5000);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Hari ini kita");
        // Indeks tetap merujuk ke `words` asli (setelah penyisipan).
        assert_eq!(lines[0].first_word, 5);
        assert_eq!(lines[0].word_count, 3);
        assert!(caption_lines(&words, 20_000, 30_000).is_empty());
    }

    #[test]
    fn same_word_count_keeps_timing() {
        let words = sample();
        let out = replace_words_text(&words, 0, 4, "Hello everyone welcome here").unwrap();
        assert_eq!(out.len(), words.len());
        assert_eq!(out[0].text, "Hello");
        assert_eq!(out[3].text, "here");
        for (a, b) in out.iter().zip(&words) {
            assert_eq!((a.start_ms, a.end_ms), (b.start_ms, b.end_ms));
        }
    }

    #[test]
    fn different_word_count_redistributes_inside_the_line_span() {
        let words = sample();
        let out =
            replace_words_text(&words, 0, 4, "Selamat datang semuanya di kanal kami").unwrap();
        assert_eq!(out.len(), words.len() - 4 + 6);
        assert_eq!((out[0].start_ms, out[5].end_ms), (1000, 3000));
        assert!(out[..6].windows(2).all(|p| p[0].end_ms == p[1].start_ms));
        assert!(out[..6].iter().all(|x| x.end_ms > x.start_ms));
        // Kata setelah baris tidak berubah.
        assert_eq!(out[6].text, "Hari");
        assert_eq!(out[6].start_ms, 4000);
    }

    #[test]
    fn empty_text_removes_the_line_and_bad_input_is_rejected() {
        let words = sample();
        let out = replace_words_text(&words, 4, 5, "   ").unwrap();
        assert_eq!(out.len(), 4);
        assert!(replace_words_text(&words, 0, 0, "x").is_err());
        assert!(replace_words_text(&words, 8, 2, "x").is_err());
        assert!(replace_words_text(&words, usize::MAX, 2, "x").is_err());
        assert!(replace_words_text(&words, 0, 1, &"a ".repeat(41)).is_err());
        assert!(replace_words_text(&words, 0, 1, &"a".repeat(201)).is_err());
    }

    #[test]
    fn ass_control_characters_are_stripped_from_edits() {
        let words = sample();
        let out = replace_words_text(&words, 0, 1, "{\\an8}Halo").unwrap();
        assert_eq!(out[0].text, "an8Halo");
        assert!(!out[0].text.contains(['{', '}', '\\']));
    }

    #[test]
    fn tight_span_still_gives_every_word_positive_duration() {
        let words = vec![w("a", 100, 101)];
        let out = replace_words_text(&words, 0, 1, "satu dua tiga").unwrap();
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|x| x.end_ms > x.start_ms));
        assert!(out.windows(2).all(|p| p[0].end_ms <= p[1].start_ms));
    }
}
