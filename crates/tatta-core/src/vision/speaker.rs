//! Pemilihan subjek aktif (pembicara) dari gerak mulut per track, dengan histeresis.
//!
//! Jeda ucapan (silence) membekukan keputusan: tidak ada perpindahan saat tidak ada yang bicara.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub struct SpeakerParams {
    /// Bobot sampel baru pada rata-rata bergerak eksponensial.
    pub ema_alpha: f32,
    /// Skor kandidat harus melebihi skor pembicara saat ini dengan faktor ini.
    pub switch_ratio: f32,
    /// ...dan bertahan selama ini sebelum perpindahan.
    pub switch_hold_ms: u64,
    /// Skor minimum agar kandidat dianggap sedang bicara.
    pub min_score: f32,
}

impl Default for SpeakerParams {
    fn default() -> Self {
        Self {
            ema_alpha: 0.3,
            switch_ratio: 1.5,
            switch_hold_ms: 600,
            min_score: 0.004,
        }
    }
}

pub struct SpeakerSelector {
    p: SpeakerParams,
    scores: HashMap<u32, f32>,
    current: Option<u32>,
    candidate: Option<(u32, u64)>, // (id, sejak t_ms)
}

impl SpeakerSelector {
    pub fn new(p: SpeakerParams) -> Self {
        Self {
            p,
            scores: HashMap::new(),
            current: None,
            candidate: None,
        }
    }

    pub fn reset(&mut self) {
        self.scores.clear();
        self.current = None;
        self.candidate = None;
    }

    /// `motions`: (id track, gerak mulut) diurutkan wajah terbesar dulu.
    /// Mengembalikan id subjek aktif (None bila tidak ada track).
    pub fn update(&mut self, t_ms: u64, motions: &[(u32, f32)], in_silence: bool) -> Option<u32> {
        if motions.is_empty() {
            self.current = None;
            self.candidate = None;
            return None;
        }
        for &(id, m) in motions {
            let s = self.scores.entry(id).or_insert(0.0);
            *s = if in_silence {
                *s * 0.9
            } else {
                *s * (1.0 - self.p.ema_alpha) + m * self.p.ema_alpha
            };
        }

        let cur_visible = self
            .current
            .filter(|c| motions.iter().any(|(id, _)| id == c));
        let Some(cur) = cur_visible else {
            // Belum ada / pembicara hilang: pilih skor tertinggi, seri → wajah terbesar.
            let best = motions
                .iter()
                .map(|(id, _)| *id)
                .max_by(|a, b| {
                    self.scores[a]
                        .total_cmp(&self.scores[b])
                        .then(std::cmp::Ordering::Greater)
                })
                .expect("motions tidak kosong");
            self.current = Some(best);
            self.candidate = None;
            return self.current;
        };

        if in_silence {
            self.candidate = None;
            return Some(cur);
        }

        let cur_score = self.scores[&cur];
        let challenger = motions
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| *id != cur)
            .max_by(|a, b| self.scores[a].total_cmp(&self.scores[b]));
        match challenger {
            Some(ch)
                if self.scores[&ch] > self.p.min_score
                    && self.scores[&ch] > cur_score * self.p.switch_ratio =>
            {
                match self.candidate {
                    Some((id, since)) if id == ch => {
                        if t_ms.saturating_sub(since) >= self.p.switch_hold_ms {
                            self.current = Some(ch);
                            self.candidate = None;
                        }
                    }
                    _ => self.candidate = Some((ch, t_ms)),
                }
            }
            _ => self.candidate = None,
        }
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(sel: &mut SpeakerSelector, steps: std::ops::Range<u64>, a: f32, b: f32) -> Option<u32> {
        let mut last = None;
        for t in steps {
            last = sel.update(t * 125, &[(1, a), (2, b)], false);
        }
        last
    }

    #[test]
    fn single_track_is_selected() {
        let mut s = SpeakerSelector::new(SpeakerParams::default());
        assert_eq!(s.update(0, &[(7, 0.0)], false), Some(7));
        assert_eq!(s.update(0, &[], false), None);
    }

    #[test]
    fn switches_only_after_sustained_dominance() {
        let mut s = SpeakerSelector::new(SpeakerParams::default());
        assert_eq!(run(&mut s, 0..20, 0.05, 0.0), Some(1)); // 1 bicara
        // 2 mulai bicara, tapi baru sebentar: masih 1
        assert_eq!(run(&mut s, 20..22, 0.0, 0.08), Some(1));
        // 2 terus dominan: pindah
        assert_eq!(run(&mut s, 22..45, 0.0, 0.08), Some(2));
    }

    #[test]
    fn silence_freezes_decision() {
        let mut s = SpeakerSelector::new(SpeakerParams::default());
        run(&mut s, 0..20, 0.05, 0.0);
        for t in 20..60 {
            assert_eq!(s.update(t * 125, &[(1, 0.0), (2, 0.09)], true), Some(1));
        }
    }

    #[test]
    fn falls_back_when_current_disappears() {
        let mut s = SpeakerSelector::new(SpeakerParams::default());
        run(&mut s, 0..10, 0.05, 0.0);
        assert_eq!(s.update(2_000, &[(2, 0.0)], false), Some(2));
    }
}
