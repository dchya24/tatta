//! Generator subtitle ASS dengan *word-highlight* (karaoke `\k`) untuk dibakar via libass.
//!
//! Dalam ASS, `PrimaryColour` adalah warna kata yang sudah/sedang diucapkan dan
//! `SecondaryColour` warna sebelum diucapkan, jadi highlight = Primary, teks biasa = Secondary.

use tatta_types::{SubtitleStyle, WordTimestamp};

const MAX_WORDS_PER_LINE: usize = 4;
const MAX_CHARS_PER_LINE: usize = 28;
const MAX_GAP_MS: u64 = 600;

#[derive(Debug, Clone)]
pub struct AssOptions {
    /// Resolusi video keluaran; ukuran font diskalakan relatif terhadap tinggi 1920.
    pub play_w: u32,
    pub play_h: u32,
    pub style: SubtitleStyle,
}

/// `#RRGGBB` → `&H00BBGGRR` (format warna ASS). Input tidak valid menjadi putih.
pub fn hex_to_ass(hex: &str) -> String {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()) {
        let (r, g, b) = (&h[0..2], &h[2..4], &h[4..6]);
        format!("&H00{b}{g}{r}").to_uppercase()
    } else {
        "&H00FFFFFF".into()
    }
}

/// Milidetik → `H:MM:SS.cc` (sentidetik).
pub fn ass_time(ms: u64) -> String {
    let cs = ms / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        (cs / 6_000) % 60,
        (cs / 100) % 60,
        cs % 100
    )
}

pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '{' | '}' | '\\' | '\n' | '\r'))
        .collect()
}

/// Kata yang tampil di klip `[clip_start_ms, clip_end_ms)`: teks dibersihkan dari karakter
/// kontrol ASS, waktu dibuat relatif terhadap awal klip dan dipotong pada batas klip, dan kata
/// kosong dibuang. Mengembalikan juga indeks asli tiap kata di `words`. Dipakai bersama oleh
/// `build_ass` dan `captions::caption_lines` agar baris di UI sama dengan yang dibakar.
pub(crate) fn clip_words(
    words: &[WordTimestamp],
    clip_start_ms: u64,
    clip_end_ms: u64,
) -> (Vec<usize>, Vec<WordTimestamp>) {
    let clip_len = clip_end_ms.saturating_sub(clip_start_ms);
    let mut idx = Vec::new();
    let mut rel = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if w.end_ms <= clip_start_ms || w.start_ms >= clip_end_ms {
            continue;
        }
        let text = clean(&w.text);
        if text.trim().is_empty() {
            continue;
        }
        idx.push(i);
        rel.push(WordTimestamp {
            text,
            start_ms: w.start_ms.saturating_sub(clip_start_ms),
            end_ms: (w.end_ms - clip_start_ms).min(clip_len),
        });
    }
    (idx, rel)
}

/// Mengelompokkan kata menjadi baris pendek yang mudah dibaca.
pub fn group_words(words: &[WordTimestamp]) -> Vec<&[WordTimestamp]> {
    let mut groups = Vec::new();
    let mut start = 0;
    let mut chars = 0;
    for (i, w) in words.iter().enumerate() {
        let len = w.text.chars().count();
        let count = i - start;
        let gap = i
            .checked_sub(1)
            .map(|p| w.start_ms.saturating_sub(words[p].end_ms))
            .unwrap_or(0);
        if count > 0
            && (count >= MAX_WORDS_PER_LINE
                || chars + len + 1 > MAX_CHARS_PER_LINE
                || gap > MAX_GAP_MS)
        {
            groups.push(&words[start..i]);
            start = i;
            chars = 0;
        }
        chars += len + 1;
        if w.text.ends_with(['.', '?', '!', '…']) {
            groups.push(&words[start..=i]);
            start = i + 1;
            chars = 0;
        }
    }
    if start < words.len() {
        groups.push(&words[start..]);
    }
    groups
}

/// Membangun dokumen ASS untuk klip `[clip_start_ms, clip_end_ms)`. Waktu dibuat relatif
/// terhadap awal klip.
pub fn build_ass(
    words: &[WordTimestamp],
    clip_start_ms: u64,
    clip_end_ms: u64,
    o: &AssOptions,
) -> String {
    let scale = o.play_h as f32 / 1920.0;
    let font_size = (o.style.size_px as f32 * scale).round().max(8.0) as u32;
    let outline = (o.style.outline_px as f32 * scale).round().max(1.0) as u32;
    let margin_v = (o.play_h as f32 * if o.play_h > o.play_w { 0.18 } else { 0.08 }) as u32;
    let margin_h = (o.play_w as f32 * 0.06) as u32;

    let mut out = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {w}\nPlayResY: {h}\nWrapStyle: 2\n\
         ScaledBorderAndShadow: yes\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,{font},{size},{hl},{base},{outline_col},&H64000000,{bold},0,0,0,100,100,0,0,\
         {border_style},{outline},0,2,{mh},{mh},{mv},1\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        w = o.play_w,
        h = o.play_h,
        font = clean(&o.style.font).replace(',', " "),
        size = font_size,
        hl = hex_to_ass(&o.style.highlight_color),
        base = hex_to_ass(&o.style.primary_color),
        outline = outline,
        // Kotak: libass memakai OutlineColour sebagai warna kotak, Outline sebagai padding.
        outline_col = if o.style.box_background {
            "&H99000000"
        } else {
            "&H00000000"
        },
        border_style = if o.style.box_background { 3 } else { 1 },
        bold = if o.style.bold { -1 } else { 0 },
        mh = margin_h,
        mv = margin_v,
    );

    let clip_len = clip_end_ms.saturating_sub(clip_start_ms);
    let (_, mut rel) = clip_words(words, clip_start_ms, clip_end_ms);
    if o.style.uppercase {
        for w in &mut rel {
            w.text = w.text.to_uppercase();
        }
    }
    let groups = group_words(&rel);
    for (gi, g) in groups.iter().enumerate() {
        let line_start = g[0].start_ms;
        let next_start = groups
            .get(gi + 1)
            .map(|n| n[0].start_ms)
            .unwrap_or(clip_len);
        let line_end = (g[g.len() - 1].end_ms + 120)
            .min(next_start.max(line_start + 1))
            .min(clip_len);
        if line_end <= line_start {
            continue;
        }
        let mut text = String::new();
        for (i, w) in g.iter().enumerate() {
            let until = g.get(i + 1).map(|n| n.start_ms).unwrap_or(w.end_ms);
            let cs = (until.saturating_sub(w.start_ms) / 10).max(1);
            text.push_str(&format!("{{\\k{cs}}}{} ", w.text.trim()));
        }
        out.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            ass_time(line_start),
            ass_time(line_end),
            text.trim_end()
        ));
    }
    out
}

/// Nama file subtitle aman untuk dirujuk filter `ass=` (hanya ASCII alfanumerik, `-`, `_`, `.`).
pub fn is_safe_filter_filename(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tatta_types::SubtitlePreset;

    fn w(t: &str, s: u64, e: u64) -> WordTimestamp {
        WordTimestamp {
            text: t.into(),
            start_ms: s,
            end_ms: e,
        }
    }

    fn opts() -> AssOptions {
        AssOptions {
            play_w: 1080,
            play_h: 1920,
            style: SubtitleStyle::default(),
        }
    }

    #[test]
    fn color_conversion_is_bgr() {
        assert_eq!(hex_to_ass("#FFD400"), "&H0000D4FF");
        assert_eq!(hex_to_ass("nonsense"), "&H00FFFFFF");
    }

    #[test]
    fn time_format() {
        assert_eq!(ass_time(0), "0:00:00.00");
        assert_eq!(ass_time(3_723_450), "1:02:03.45");
    }

    #[test]
    fn groups_by_count_gap_and_sentence() {
        let words = [
            w("a", 0, 100),
            w("b", 100, 200),
            w("c", 200, 300),
            w("d", 300, 400),
            w("e", 400, 500),
            w("f", 3000, 3100),
            w("g.", 3100, 3200),
            w("h", 3200, 3300),
        ];
        let sizes: Vec<_> = group_words(&words).iter().map(|g| g.len()).collect();
        assert_eq!(sizes, [4, 1, 2, 1]); // 4 kata | e (jeda) | f g. | h
    }

    #[test]
    fn builds_relative_karaoke_lines() {
        let words = [
            w("Halo", 10_000, 10_400),
            w("dunia.", 10_400, 11_000),
            w("di luar", 50_000, 51_000),
        ];
        let ass = build_ass(&words, 10_000, 20_000, &opts());
        assert!(ass.contains("PlayResX: 1080"));
        assert!(ass.contains(
            "Dialogue: 0,0:00:00.00,0:00:01.12,Default,,0,0,0,,{\\k40}Halo {\\k60}dunia."
        ));
        assert!(!ass.contains("di luar")); // di luar rentang klip
    }

    #[test]
    fn font_scales_with_play_height() {
        let small = AssOptions {
            play_w: 1920,
            play_h: 1080,
            style: SubtitleStyle::default(),
        };
        let ass = build_ass(&[], 0, 1000, &small);
        assert!(ass.contains("Default,Inter,41,")); // 72 * 1080/1920 = 40.5 → 41
    }

    #[test]
    fn strips_override_braces() {
        let ass = build_ass(&[w("{\\b1}hi", 0, 500)], 0, 1000, &opts());
        assert!(!ass.contains("{\\b1}"));
        assert!(ass.contains("b1hi"));
    }

    #[test]
    fn filename_safety() {
        assert!(is_safe_filter_filename("clip-01.ass"));
        assert!(!is_safe_filter_filename("a b.ass"));
        assert!(!is_safe_filter_filename("a'b.ass"));
        assert!(!is_safe_filter_filename(""));
    }

    fn ass_for(style: SubtitleStyle) -> String {
        let words = vec![WordTimestamp {
            text: "halo".into(),
            start_ms: 0,
            end_ms: 500,
        }];
        let o = AssOptions {
            play_w: 1080,
            play_h: 1920,
            style,
        };
        build_ass(&words, 0, 1_000, &o)
    }

    #[test]
    fn presets_change_ass_output() {
        let classic = ass_for(SubtitlePreset::Classic.style());
        assert!(classic.contains("&H00000000,&H64000000,-1,0,0,0,100,100,0,0,1,"));
        assert!(classic.contains("halo"));

        let bold = ass_for(SubtitlePreset::Bold.style());
        assert!(bold.contains("HALO"), "{bold}");

        let minimal = ass_for(SubtitlePreset::Minimal.style());
        assert!(
            minimal.contains("&H64000000,0,0,0,0,100,100,0,0,1,"),
            "{minimal}"
        );

        let boxed = ass_for(SubtitlePreset::Boxed.style());
        assert!(
            boxed.contains("&H99000000,&H64000000,-1,0,0,0,100,100,0,0,3,"),
            "{boxed}"
        );
    }

    #[test]
    fn all_presets_are_distinct_and_default_is_classic() {
        let styles: Vec<_> = SubtitlePreset::ALL.iter().map(|p| p.style()).collect();
        for (i, a) in styles.iter().enumerate() {
            for b in &styles[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(SubtitleStyle::default(), SubtitlePreset::Classic.style());
    }

    #[test]
    fn old_style_json_without_new_fields_still_loads() {
        let json = r##"{"font":"Inter","size_px":72,"primary_color":"#FFFFFF","highlight_color":"#FFD400","outline_px":6}"##;
        let s: SubtitleStyle = serde_json::from_str(json).expect("json lama valid");
        assert!(s.bold && !s.uppercase && !s.box_background);
    }
}
