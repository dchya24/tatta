//! Tracker wajah sederhana berbasis IoU greedy antar frame sampel.

use super::detect::FaceBox;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    pub id: u32,
    pub bbox: FaceBox,
    pub last_ms: u64,
}

pub struct Tracker {
    tracks: Vec<Track>,
    next_id: u32,
    iou_min: f32,
    max_age_ms: u64,
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new(0.2, 1_500)
    }
}

impl Tracker {
    pub fn new(iou_min: f32, max_age_ms: u64) -> Self {
        Self {
            tracks: Vec::new(),
            next_id: 1,
            iou_min,
            max_age_ms,
        }
    }

    /// Melupakan semua track (mis. pada pergantian scene). ID tidak dipakai ulang.
    pub fn reset(&mut self) {
        self.tracks.clear();
    }

    /// Mengasosiasikan deteksi ke track; mengembalikan track yang diperbarui pada frame ini,
    /// diurutkan dari wajah terbesar.
    pub fn update(&mut self, t_ms: u64, faces: &[FaceBox]) -> Vec<Track> {
        self.tracks
            .retain(|t| t_ms.saturating_sub(t.last_ms) <= self.max_age_ms);

        let mut order: Vec<&FaceBox> = faces.iter().collect();
        order.sort_by(|a, b| b.area().total_cmp(&a.area()));

        let mut matched_now: Vec<u32> = Vec::new();
        let mut updated: Vec<Track> = Vec::new();
        for f in order {
            let best = self
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| !matched_now.contains(&t.id))
                .map(|(i, t)| (i, t.bbox.iou(f)))
                .filter(|(_, iou)| *iou >= self.iou_min)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let track = match best {
                Some((i, _)) => {
                    self.tracks[i].bbox = *f;
                    self.tracks[i].last_ms = t_ms;
                    self.tracks[i]
                }
                None => {
                    let t = Track {
                        id: self.next_id,
                        bbox: *f,
                        last_ms: t_ms,
                    };
                    self.next_id += 1;
                    self.tracks.push(t);
                    t
                }
            };
            matched_now.push(track.id);
            updated.push(track);
        }
        updated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fb(x: f32) -> FaceBox {
        FaceBox {
            x,
            y: 0.3,
            w: 0.15,
            h: 0.2,
            score: 0.9,
        }
    }

    #[test]
    fn keeps_id_for_moving_face_and_separates_two_faces() {
        let mut t = Tracker::default();
        let a = t.update(0, &[fb(0.10), fb(0.70)]);
        assert_eq!(a.len(), 2);
        let b = t.update(125, &[fb(0.12), fb(0.69)]);
        let mut ids_a: Vec<_> = a.iter().map(|x| x.id).collect();
        let mut ids_b: Vec<_> = b.iter().map(|x| x.id).collect();
        ids_a.sort();
        ids_b.sort();
        assert_eq!(ids_a, ids_b);
    }

    #[test]
    fn new_id_after_expiry_and_reset() {
        let mut t = Tracker::new(0.2, 500);
        let first = t.update(0, &[fb(0.1)])[0].id;
        assert_ne!(t.update(2_000, &[fb(0.1)])[0].id, first); // kedaluwarsa
        let before = t.update(2_100, &[fb(0.1)])[0].id;
        t.reset();
        assert_ne!(t.update(2_200, &[fb(0.1)])[0].id, before);
    }

    #[test]
    fn largest_face_first() {
        let mut t = Tracker::default();
        let big = FaceBox {
            x: 0.5,
            y: 0.2,
            w: 0.3,
            h: 0.4,
            score: 0.9,
        };
        let out = t.update(0, &[fb(0.1), big]);
        assert_eq!(out[0].bbox, big);
    }
}
