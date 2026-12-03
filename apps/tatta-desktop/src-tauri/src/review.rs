//! Halaman review klip (PRD F-11): tampilan proyek, persetujuan, dan render ulang satu klip
//! dengan batas (trim) dan teks subtitle yang disunting.
//!
//! Berkas per proyek (di `projects/<id>/`):
//! - `project.json`: sumber video dan pengaturan yang dibutuhkan untuk render ulang;
//! - `candidates.json` + `work/transcript.json`: keluaran pipeline (tidak pernah diubah di sini);
//! - `review.json`: suntingan pengguna per klip (batas, teks subtitle, persetujuan).
//!
//! Logika murni Rust tanpa Tauri agar teruji. Menyunting klip tidak mengubah hasil pipeline,
//! hanya `review.json` dan file video klip (ditimpa atomik).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tatta_core::ingest::local;
use tatta_core::media::encoder::VideoEncoder;
use tatta_core::pipeline::{ClipRenderJob, JobContext, RenderSettings, render_clip};
use tatta_core::reframe::analyze::ReframeConfig;
use tatta_core::render::captions::{CaptionLine, caption_lines, replace_words_text};
use tatta_core::render::cut::clip_filename;
use tatta_types::{
    ClipCandidate, ProgressSink, SubtitlePreset, TattaError, TattaResult, Transcript, WordTimestamp,
};

const MIN_CLIP_MS: u64 = 1_000;
const MAX_CLIP_MS: u64 = 600_000;

fn invalid(msg: impl Into<String>) -> TattaError {
    TattaError::InvalidInput(msg.into())
}

/// `proj-<digit>` saja (mencegah path traversal dari id yang dikirim UI).
pub fn is_valid_project_id(id: &str) -> bool {
    id.strip_prefix("proj-")
        .is_some_and(|n| !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_digit()))
}

// ---------- berkas di disk ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub source_path: PathBuf,
    pub title: String,
    pub source_duration_ms: u64,
    pub subtitle_preset: SubtitlePreset,
    /// Ada transkrip (whisper aktif), jadi subtitle bisa dibakar.
    pub has_transcript: bool,
    pub created_ms: u128,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct ClipEdit {
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    /// Daftar kata hasil suntingan teks (absolut); `None` = pakai transkrip asli.
    words: Option<Vec<WordTimestamp>>,
    approved: Option<bool>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ReviewFile {
    clips: BTreeMap<String, ClipEdit>,
}

/// Menulis JSON secara atomik (file sementara lalu rename) agar crash tidak merusak berkas.
fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> TattaResult<()> {
    let json = serde_json::to_vec_pretty(value)
        .map_err(|e| TattaError::Io(format!("serialisasi: {e}")))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> TattaResult<T> {
    let bytes =
        std::fs::read(path).map_err(|e| TattaError::Io(format!("{}: {e}", path.display())))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| TattaError::Io(format!("{} rusak: {e}", path.display())))
}

pub fn write_project_meta(project_dir: &Path, meta: &ProjectMeta) -> TattaResult<()> {
    std::fs::create_dir_all(project_dir)?;
    write_json_atomic(&project_dir.join("project.json"), meta)
}

// ---------- DTO ke UI ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineDto {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipView {
    pub id: String,
    pub title: String,
    pub reason: String,
    pub score: f32,
    pub original_start_ms: u64,
    pub original_end_ms: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    /// Path file klip hasil render; `None` bila belum ada.
    pub output_path: Option<String>,
    /// `None` = belum diputuskan.
    pub approved: Option<bool>,
    /// Batas atau teks sudah disunting dari hasil pipeline.
    pub edited: bool,
    pub lines: Vec<LineDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub project_id: String,
    pub title: String,
    pub source_duration_ms: u64,
    /// Subtitle bisa disunting hanya bila ada transkrip.
    pub has_transcript: bool,
    pub clips: Vec<ClipView>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineEdit {
    /// Indeks baris pada `ClipView::lines` yang dilihat pengguna.
    pub index: usize,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RerenderRequest {
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default)]
    pub lines: Vec<LineEdit>,
}

/// Ringkasan satu proyek untuk halaman riwayat (F-13).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub project_id: String,
    pub title: String,
    pub created_ms: u64,
    pub source_duration_ms: u64,
    pub clip_count: usize,
    pub approved_count: usize,
    /// Pipeline sudah menghasilkan kandidat, jadi bisa dibuka untuk review.
    pub ready: bool,
}

/// Hasil ekspor klip yang disetujui.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub dir: String,
    pub files: Vec<String>,
}

// ---------- logika murni ----------

/// Nama tujuan yang belum dipakai di `dir`: `nama.mp4`, lalu `nama-2.mp4`, `nama-3.mp4`, dst.
/// Ekspor tidak pernah menimpa file yang sudah ada.
pub fn unique_dest(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    (2..)
        .map(|n| {
            if ext.is_empty() {
                dir.join(format!("{stem}-{n}"))
            } else {
                dir.join(format!("{stem}-{n}.{ext}"))
            }
        })
        .find(|p| !p.exists())
        .expect("rentang tak terbatas")
}

pub fn validate_bounds(start_ms: u64, end_ms: u64, source_duration_ms: u64) -> TattaResult<()> {
    if end_ms <= start_ms {
        return Err(invalid("akhir klip harus setelah awal"));
    }
    let len = end_ms - start_ms;
    if !(MIN_CLIP_MS..=MAX_CLIP_MS).contains(&len) {
        return Err(invalid("durasi klip harus antara 1 detik dan 10 menit"));
    }
    if end_ms > source_duration_ms {
        return Err(invalid("akhir klip melewati durasi video sumber"));
    }
    Ok(())
}

/// Menerapkan suntingan teks baris. Indeks merujuk ke `lines` (yang dilihat pengguna); diterapkan
/// dari baris terakhir ke awal agar perubahan jumlah kata tidak menggeser indeks baris lain.
pub fn apply_line_edits(
    words: &[WordTimestamp],
    lines: &[CaptionLine],
    edits: &[LineEdit],
) -> TattaResult<Vec<WordTimestamp>> {
    let mut sorted: Vec<&LineEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse(e.index));
    if sorted.windows(2).any(|p| p[0].index == p[1].index) {
        return Err(invalid("suntingan ganda untuk baris yang sama"));
    }
    let mut out = words.to_vec();
    for e in sorted {
        let line = lines
            .get(e.index)
            .ok_or_else(|| invalid(format!("baris subtitle {} tidak ada", e.index)))?;
        // Lewati bila teks tidak berubah agar waktu tiap kata tetap utuh.
        if e.text.split_whitespace().eq(line.text.split_whitespace()) {
            continue;
        }
        out = replace_words_text(&out, line.first_word, line.word_count, &e.text)?;
    }
    Ok(out)
}

fn load_transcript_words(dir: &Path) -> Vec<WordTimestamp> {
    read_json::<Transcript>(&dir.join("work").join("transcript.json"))
        .map(|t| t.segments.into_iter().flat_map(|s| s.words).collect())
        .unwrap_or_default()
}

/// Daftar proyek di `projects_dir`, terbaru dulu. Folder tanpa `project.json` valid atau dengan
/// `project.json` rusak dilewati (riwayat tidak boleh gagal karena satu proyek).
pub fn list_projects(projects_dir: &Path) -> Vec<ProjectSummary> {
    let Ok(entries) = std::fs::read_dir(projects_dir) else {
        return Vec::new();
    };
    let mut out: Vec<ProjectSummary> = entries
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            if !is_valid_project_id(&id) || !e.path().is_dir() {
                return None;
            }
            let meta: ProjectMeta = read_json(&e.path().join("project.json")).ok()?;
            let candidates: Option<Vec<ClipCandidate>> =
                read_json(&e.path().join("candidates.json")).ok();
            let review: ReviewFile = read_json(&e.path().join("review.json")).unwrap_or_default();
            let approved_count = candidates.as_ref().map_or(0, |cs| {
                cs.iter()
                    .filter(|c| review.clips.get(&c.id).and_then(|x| x.approved) == Some(true))
                    .count()
            });
            Some(ProjectSummary {
                project_id: id,
                title: meta.title,
                created_ms: u64::try_from(meta.created_ms).unwrap_or(u64::MAX),
                source_duration_ms: meta.source_duration_ms,
                clip_count: candidates.as_ref().map_or(0, Vec::len),
                approved_count,
                ready: candidates.is_some(),
            })
        })
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.created_ms));
    out
}

// ---------- proyek ----------

pub struct Project {
    id: String,
    dir: PathBuf,
}

impl Project {
    pub fn open(projects_dir: &Path, id: &str) -> TattaResult<Self> {
        if !is_valid_project_id(id) {
            return Err(invalid("id proyek tidak valid"));
        }
        let dir = projects_dir.join(id);
        if !dir.join("project.json").is_file() || !dir.join("candidates.json").is_file() {
            return Err(invalid(
                "proyek tidak ditemukan atau belum selesai diproses",
            ));
        }
        Ok(Self {
            id: id.to_owned(),
            dir,
        })
    }

    fn meta(&self) -> TattaResult<ProjectMeta> {
        read_json(&self.dir.join("project.json"))
    }

    fn candidates(&self) -> TattaResult<Vec<ClipCandidate>> {
        read_json(&self.dir.join("candidates.json"))
    }

    fn review(&self) -> ReviewFile {
        // Berkas belum ada atau rusak: mulai dari kosong, jangan menggagalkan review.
        read_json(&self.dir.join("review.json")).unwrap_or_default()
    }

    fn save_review(&self, r: &ReviewFile) -> TattaResult<()> {
        write_json_atomic(&self.dir.join("review.json"), r)
    }

    fn output_path(&self, index: usize, title: &str) -> PathBuf {
        self.dir.join(clip_filename(index + 1, title))
    }

    fn clip_view(
        &self,
        index: usize,
        c: &ClipCandidate,
        edit: Option<&ClipEdit>,
        transcript_words: &[WordTimestamp],
    ) -> ClipView {
        let start_ms = edit.and_then(|e| e.start_ms).unwrap_or(c.start_ms);
        let end_ms = edit.and_then(|e| e.end_ms).unwrap_or(c.end_ms);
        let words = edit
            .and_then(|e| e.words.as_deref())
            .unwrap_or(transcript_words);
        let out = self.output_path(index, &c.title);
        ClipView {
            id: c.id.clone(),
            title: c.title.clone(),
            reason: c.reason.clone(),
            score: c.score,
            original_start_ms: c.start_ms,
            original_end_ms: c.end_ms,
            start_ms,
            end_ms,
            output_path: out.is_file().then(|| out.to_string_lossy().into_owned()),
            approved: edit.and_then(|e| e.approved),
            edited: edit
                .is_some_and(|e| e.words.is_some() || start_ms != c.start_ms || end_ms != c.end_ms),
            lines: caption_lines(words, start_ms, end_ms)
                .into_iter()
                .enumerate()
                .map(|(index, l)| LineDto {
                    index,
                    start_ms: l.start_ms,
                    end_ms: l.end_ms,
                    text: l.text,
                })
                .collect(),
        }
    }

    pub fn view(&self) -> TattaResult<ProjectView> {
        let meta = self.meta()?;
        let review = self.review();
        let transcript_words = load_transcript_words(&self.dir);
        let clips = self
            .candidates()?
            .iter()
            .enumerate()
            .map(|(i, c)| self.clip_view(i, c, review.clips.get(&c.id), &transcript_words))
            .collect();
        Ok(ProjectView {
            project_id: self.id.clone(),
            title: meta.title,
            source_duration_ms: meta.source_duration_ms,
            has_transcript: meta.has_transcript,
            clips,
        })
    }

    fn find(&self, clip_id: &str) -> TattaResult<(usize, ClipCandidate)> {
        self.candidates()?
            .into_iter()
            .enumerate()
            .find(|(_, c)| c.id == clip_id)
            .ok_or_else(|| invalid(format!("klip tidak ditemukan: {clip_id}")))
    }

    /// `None` = belum diputuskan.
    pub fn set_approval(&self, clip_id: &str, approved: Option<bool>) -> TattaResult<()> {
        self.find(clip_id)?;
        let mut review = self.review();
        review.clips.entry(clip_id.to_owned()).or_default().approved = approved;
        self.save_review(&review)
    }

    /// Menyalin klip yang disetujui (dan sudah dirender) ke `dest`, bernama dari judul klip
    /// (`01_judul-klip.mp4`). Tidak menimpa file yang ada.
    pub fn export_approved(&self, dest: &Path) -> TattaResult<ExportResult> {
        if !dest.is_dir() {
            return Err(invalid("folder tujuan tidak ditemukan"));
        }
        let review = self.review();
        let mut files = Vec::new();
        for (i, c) in self.candidates()?.iter().enumerate() {
            if review.clips.get(&c.id).and_then(|e| e.approved) != Some(true) {
                continue;
            }
            let src = self.output_path(i, &c.title);
            if !src.is_file() {
                continue;
            }
            let name = clip_filename(i + 1, &c.title);
            let target = unique_dest(dest, &name);
            std::fs::copy(&src, &target)?;
            files.push(target.to_string_lossy().into_owned());
        }
        if files.is_empty() {
            return Err(invalid("belum ada klip yang disetujui untuk diekspor"));
        }
        Ok(ExportResult {
            dir: dest.to_string_lossy().into_owned(),
            files,
        })
    }

    /// Merender ulang satu klip dengan batas baru dan suntingan teks. File klip ditimpa atomik;
    /// bila render gagal, file lama tetap utuh.
    pub async fn rerender(
        &self,
        clip_id: &str,
        req: &RerenderRequest,
        sink: &dyn ProgressSink,
        encoder: VideoEncoder,
    ) -> TattaResult<ClipView> {
        let meta = self.meta()?;
        let (index, original) = self.find(clip_id)?;
        validate_bounds(req.start_ms, req.end_ms, meta.source_duration_ms)?;

        let mut review = self.review();
        let transcript_words = load_transcript_words(&self.dir);
        let current = review.clips.get(clip_id).cloned().unwrap_or_default();
        let current_words = current
            .words
            .clone()
            .unwrap_or_else(|| transcript_words.clone());
        let current_start = current.start_ms.unwrap_or(original.start_ms);
        let current_end = current.end_ms.unwrap_or(original.end_ms);

        // Indeks baris merujuk ke batas yang tersimpan saat ini (yang dilihat pengguna).
        let lines = caption_lines(&current_words, current_start, current_end);
        let new_words = apply_line_edits(&current_words, &lines, &req.lines)?;
        let words_changed = !req.lines.is_empty() && new_words != current_words;

        let source = local::probe(&meta.source_path).await.map_err(|e| {
            TattaError::InvalidInput(format!("video sumber tidak bisa dibuka ({e})"))
        })?;
        let clip = ClipCandidate {
            start_ms: req.start_ms,
            end_ms: req.end_ms,
            ..original.clone()
        };
        let out = self.output_path(index, &original.title);
        let tmp = out.with_file_name(format!(
            "tmp-{}",
            out.file_name()
                .map_or_else(|| "klip.mp4".into(), |n| n.to_string_lossy().into_owned(),)
        ));
        let reframe = ReframeConfig::default();
        let style = meta.subtitle_preset.style();
        let ctx = JobContext {
            job_id: self.id.clone(),
            sink,
            store: None,
        };
        let work = self.dir.join("work");
        std::fs::create_dir_all(&work)?;
        let label = format!("1/1: {}", original.title);
        let result = render_clip(
            &ctx,
            &ClipRenderJob {
                source: &source,
                clip: &clip,
                out: &tmp,
                ass_dir: &work,
                words: &new_words,
                silences: &[],
                label: &label,
                settings: &RenderSettings {
                    reframe: Some(&reframe),
                    subtitle_style: &style,
                    burn: meta.has_transcript && !new_words.is_empty(),
                    encoder,
                },
            },
            None,
        )
        .await;
        match result {
            Ok(()) => std::fs::rename(&tmp, &out)?,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        }

        let entry = review.clips.entry(clip_id.to_owned()).or_default();
        entry.start_ms = Some(req.start_ms);
        entry.end_ms = Some(req.end_ms);
        if words_changed {
            entry.words = Some(new_words);
        }
        let entry = entry.clone();
        self.save_review(&review)?;
        Ok(self.clip_view(index, &original, Some(&entry), &transcript_words))
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::Mutex;

    use tatta_types::{JobProgressEvent, TranscriptSegment};

    use super::*;

    fn w(text: &str, start_ms: u64, end_ms: u64) -> WordTimestamp {
        WordTimestamp {
            text: text.into(),
            start_ms,
            end_ms,
        }
    }

    fn words() -> Vec<WordTimestamp> {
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

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tatta-review-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn candidate(id: &str, title: &str, start_ms: u64, end_ms: u64) -> ClipCandidate {
        ClipCandidate {
            id: id.into(),
            title: title.into(),
            reason: "alasan".into(),
            score: 0.9,
            start_ms,
            end_ms,
        }
    }

    /// Proyek tiruan: meta, kandidat, transkrip, dan file klip hasil render.
    fn make_project(root: &Path, source: &Path, duration_ms: u64) -> Project {
        let dir = root.join("proj-1");
        std::fs::create_dir_all(dir.join("work")).unwrap();
        write_project_meta(
            &dir,
            &ProjectMeta {
                source_path: source.to_path_buf(),
                title: "Episode".into(),
                source_duration_ms: duration_ms,
                subtitle_preset: SubtitlePreset::Classic,
                has_transcript: true,
                created_ms: 1,
            },
        )
        .unwrap();
        let cands = vec![
            candidate("clip-01", "Klip Satu", 1000, 6000),
            candidate("clip-02", "Klip Dua", 7000, 9000),
        ];
        write_json_atomic(&dir.join("candidates.json"), &cands).unwrap();
        let transcript = Transcript {
            language: Some("id".into()),
            segments: vec![TranscriptSegment {
                start_ms: 1000,
                end_ms: 6000,
                text: "x".into(),
                words: words(),
            }],
        };
        write_json_atomic(&dir.join("work").join("transcript.json"), &transcript).unwrap();
        std::fs::write(dir.join(clip_filename(1, "Klip Satu")), b"video").unwrap();
        Project::open(root, "proj-1").unwrap()
    }

    #[test]
    fn project_ids_and_paths_are_validated() {
        let root = tmp("open");
        assert!(Project::open(&root, "../x").is_err());
        assert!(Project::open(&root, "proj-").is_err());
        assert!(Project::open(&root, "proj-99").is_err(), "belum ada");
        make_project(&root, Path::new("/tidak/ada.mp4"), 10_000);
        assert!(Project::open(&root, "proj-1").is_ok());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bounds_validation() {
        assert!(validate_bounds(1000, 5000, 10_000).is_ok());
        assert!(validate_bounds(5000, 5000, 10_000).is_err());
        assert!(validate_bounds(5000, 4000, 10_000).is_err());
        assert!(
            validate_bounds(0, 500, 10_000).is_err(),
            "kurang dari 1 dtk"
        );
        assert!(
            validate_bounds(0, 700_000, 800_000).is_err(),
            "lebih dari 10 menit"
        );
        assert!(
            validate_bounds(0, 10_001, 10_000).is_err(),
            "melewati sumber"
        );
    }

    #[test]
    fn view_merges_pipeline_output_with_defaults() {
        let root = tmp("view");
        let p = make_project(&root, Path::new("/x.mp4"), 10_000);
        let v = p.view().unwrap();
        assert_eq!(
            (v.project_id.as_str(), v.title.as_str()),
            ("proj-1", "Episode")
        );
        assert!(v.has_transcript);
        assert_eq!(v.clips.len(), 2);
        let c = &v.clips[0];
        assert_eq!((c.start_ms, c.end_ms), (1000, 6000));
        assert!(!c.edited);
        assert_eq!(c.approved, None);
        assert!(
            c.output_path
                .as_deref()
                .is_some_and(|p| p.ends_with("01_klip-satu.mp4"))
        );
        assert_eq!(c.lines[0].text, "Halo semua selamat datang.");
        assert_eq!(c.lines[1].text, "Hari ini kita belajar");
        // Klip kedua belum punya file hasil render.
        assert_eq!(v.clips[1].output_path, None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn approval_persists_and_can_be_cleared() {
        let root = tmp("approval");
        let p = make_project(&root, Path::new("/x.mp4"), 10_000);
        p.set_approval("clip-01", Some(true)).unwrap();
        p.set_approval("clip-02", Some(false)).unwrap();
        let again = Project::open(&root, "proj-1").unwrap().view().unwrap();
        assert_eq!(again.clips[0].approved, Some(true));
        assert_eq!(again.clips[1].approved, Some(false));
        assert!(!again.clips[0].edited, "persetujuan bukan suntingan");
        p.set_approval("clip-01", None).unwrap();
        assert_eq!(p.view().unwrap().clips[0].approved, None);
        assert!(p.set_approval("clip-99", Some(true)).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn export_copies_only_approved_rendered_clips_without_overwriting() {
        let root = tmp("export");
        let p = make_project(&root, Path::new("/x.mp4"), 10_000);
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();

        // Belum ada yang disetujui.
        assert!(p.export_approved(&dest).is_err());
        // Disetujui tetapi belum dirender (clip-02 tidak punya file) tetap dilewati.
        p.set_approval("clip-02", Some(true)).unwrap();
        assert!(p.export_approved(&dest).is_err());

        p.set_approval("clip-01", Some(true)).unwrap();
        let r = p.export_approved(&dest).unwrap();
        assert_eq!(r.files.len(), 1);
        assert!(dest.join("01_klip-satu.mp4").is_file());

        // Ekspor kedua tidak menimpa.
        let r2 = p.export_approved(&dest).unwrap();
        assert!(r2.files[0].ends_with("01_klip-satu-2.mp4"));
        assert!(p.export_approved(&root.join("nope")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn history_lists_newest_first_and_skips_broken_projects() {
        let root = tmp("history");
        make_project(&root, Path::new("/x.mp4"), 10_000);
        // Proyek lebih baru yang belum selesai (tanpa candidates.json).
        let newer = root.join("proj-2");
        write_project_meta(
            &newer,
            &ProjectMeta {
                source_path: "/y.mp4".into(),
                title: "Baru".into(),
                source_duration_ms: 5_000,
                subtitle_preset: SubtitlePreset::Classic,
                has_transcript: false,
                created_ms: 99,
            },
        )
        .unwrap();
        // Rusak dan bukan proyek: dilewati.
        std::fs::create_dir_all(root.join("proj-3")).unwrap();
        std::fs::write(root.join("proj-3").join("project.json"), b"{rusak").unwrap();
        std::fs::create_dir_all(root.join("lain")).unwrap();

        Project::open(&root, "proj-1")
            .unwrap()
            .set_approval("clip-01", Some(true))
            .unwrap();
        let list = list_projects(&root);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].project_id, "proj-2");
        assert!(!list[0].ready);
        assert_eq!(list[1].project_id, "proj-1");
        assert!(list[1].ready);
        assert_eq!((list[1].clip_count, list[1].approved_count), (2, 1));
        assert!(list_projects(&root.join("tidak-ada")).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn corrupt_review_file_does_not_break_the_view() {
        let root = tmp("corrupt");
        let p = make_project(&root, Path::new("/x.mp4"), 10_000);
        std::fs::write(root.join("proj-1").join("review.json"), b"{rusak").unwrap();
        assert_eq!(p.view().unwrap().clips.len(), 2);
        p.set_approval("clip-01", Some(true)).unwrap(); // dan bisa ditimpa
        assert_eq!(p.view().unwrap().clips[0].approved, Some(true));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn line_edits_apply_back_to_front_so_indices_stay_valid() {
        let ws = words();
        let lines = caption_lines(&ws, 0, 10_000);
        assert_eq!(lines.len(), 3);
        let out = apply_line_edits(
            &ws,
            &lines,
            &[
                // Baris 0 bertambah kata, baris 1 berkurang: tanpa urutan terbalik indeks bergeser.
                LineEdit {
                    index: 0,
                    text: "Selamat datang semuanya di kanal kami".into(),
                },
                LineEdit {
                    index: 1,
                    text: "Mari belajar".into(),
                },
            ],
        )
        .unwrap();
        let texts: Vec<&str> = out.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Selamat", "datang", "semuanya", "di", "kanal", "kami", "Mari", "belajar", "Rust"
            ]
        );
        // Baris ketiga ("Rust") tidak tersentuh.
        assert_eq!(
            out.last().map(|x| (x.start_ms, x.end_ms)),
            Some((5600, 6000))
        );
    }

    #[test]
    fn unchanged_text_keeps_word_timing_and_bad_edits_are_rejected() {
        let ws = words();
        let lines = caption_lines(&ws, 0, 10_000);
        let same = apply_line_edits(
            &ws,
            &lines,
            &[LineEdit {
                index: 0,
                text: "  Halo  semua selamat datang. ".into(),
            }],
        )
        .unwrap();
        assert_eq!(same, ws);
        let bad_index = [LineEdit {
            index: 9,
            text: "x".into(),
        }];
        assert!(apply_line_edits(&ws, &lines, &bad_index).is_err());
        let dup = [
            LineEdit {
                index: 0,
                text: "a".into(),
            },
            LineEdit {
                index: 0,
                text: "b".into(),
            },
        ];
        assert!(apply_line_edits(&ws, &lines, &dup).is_err());
    }

    #[test]
    fn request_deserializes_from_the_ui_contract() {
        let r: RerenderRequest = serde_json::from_str(
            r#"{"startMs":1000,"endMs":5000,"lines":[{"index":1,"text":"halo"}]}"#,
        )
        .unwrap();
        assert_eq!((r.start_ms, r.end_ms, r.lines.len()), (1000, 5000, 1));
        let none: RerenderRequest = serde_json::from_str(r#"{"startMs":0,"endMs":2000}"#).unwrap();
        assert!(none.lines.is_empty());
    }

    #[test]
    fn view_serializes_camel_case() {
        let root = tmp("json");
        let p = make_project(&root, Path::new("/x.mp4"), 10_000);
        let v = serde_json::to_value(p.view().unwrap()).unwrap();
        assert_eq!(v["sourceDurationMs"], 10_000);
        assert_eq!(v["clips"][0]["originalStartMs"], 1000);
        assert_eq!(v["clips"][0]["lines"][0]["startMs"], 1000);
        let _ = std::fs::remove_dir_all(root);
    }

    // ----- render ulang sungguhan dengan ffmpeg (dilewati bila libx264/libass tidak ada) -----

    fn ffmpeg_has(kind: &str, name: &str) -> bool {
        Command::new("ffmpeg")
            .args(["-hide_banner", kind])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains(name))
            .unwrap_or(false)
    }

    fn make_source(path: &Path) {
        let status = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=640x360:rate=25",
            ])
            .args(["-f", "lavfi", "-i", "sine=frequency=440"])
            .args([
                "-t",
                "10",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    struct Events(Mutex<Vec<JobProgressEvent>>);
    impl ProgressSink for Events {
        fn emit(&self, e: JobProgressEvent) {
            self.0.lock().unwrap().push(e);
        }
    }

    #[tokio::test]
    async fn rerender_applies_trim_and_caption_edits_atomically() {
        if !ffmpeg_has("-encoders", "libx264") {
            eprintln!("ffmpeg/libx264 tidak tersedia, tes dilewati");
            return;
        }
        let root = tmp("rerender");
        let source = root.join("sumber.mp4");
        make_source(&source);
        let p = make_project(&root, &source, 10_000);
        let sink = Events(Mutex::new(Vec::new()));

        // Trim akhir klip: 1,0–6,0 dtk menjadi 1,0–5,0 dtk, dan ubah teks baris pertama.
        let view = p
            .rerender(
                "clip-01",
                &RerenderRequest {
                    start_ms: 1000,
                    end_ms: 5000,
                    lines: vec![LineEdit {
                        index: 0,
                        text: "Selamat pagi semuanya".into(),
                    }],
                },
                &sink,
                VideoEncoder::Software,
            )
            .await
            .unwrap();
        assert_eq!((view.start_ms, view.end_ms), (1000, 5000));
        assert!(view.edited);
        let out = PathBuf::from(view.output_path.clone().unwrap());
        let probed = local::probe(&out).await.unwrap();
        assert!(
            probed.duration_ms.abs_diff(4000) < 400,
            "{}",
            probed.duration_ms
        );
        assert_eq!((probed.width, probed.height), (1080, 1920));
        assert!(
            !out.with_file_name("tmp-01_klip-satu.mp4").exists(),
            "file sementara tertinggal"
        );
        assert!(
            sink.0
                .lock()
                .unwrap()
                .iter()
                .any(|e| e.message.starts_with("merender"))
        );

        // Suntingan tersimpan di review.json dan terbaca saat proyek dibuka ulang.
        let again = Project::open(&root, "proj-1").unwrap().view().unwrap();
        let c = &again.clips[0];
        assert_eq!((c.start_ms, c.end_ms), (1000, 5000));
        assert!(
            c.lines
                .iter()
                .any(|l| l.text.contains("Selamat pagi semuanya")),
            "{:?}",
            c.lines
        );
        // Hasil pipeline tidak berubah.
        assert_eq!((c.original_start_ms, c.original_end_ms), (1000, 6000));
        if ffmpeg_has("-filters", " ass ") {
            let ass = std::fs::read_to_string(root.join("proj-1/work/clip-01.ass")).unwrap();
            assert!(ass.contains("Selamat"), "{ass}");
        }

        // Render ulang kedua memakai teks tersimpan (indeks baris dari keadaan terbaru).
        let second = p
            .rerender(
                "clip-01",
                &RerenderRequest {
                    start_ms: 1000,
                    end_ms: 5000,
                    lines: vec![],
                },
                &sink,
                VideoEncoder::Software,
            )
            .await
            .unwrap();
        assert!(second.lines.iter().any(|l| l.text.contains("Selamat pagi")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn failed_rerender_keeps_the_old_file_and_review_untouched() {
        if !ffmpeg_has("-encoders", "libx264") {
            return;
        }
        let root = tmp("rerender-fail");
        // Sumber tidak ada: render ulang gagal sebelum menyentuh apa pun.
        let p = make_project(&root, &root.join("hilang.mp4"), 10_000);
        let before =
            std::fs::read(root.join("proj-1").join(clip_filename(1, "Klip Satu"))).unwrap();
        let sink = Events(Mutex::new(Vec::new()));
        let err = p
            .rerender(
                "clip-01",
                &RerenderRequest {
                    start_ms: 2000,
                    end_ms: 5000,
                    lines: vec![],
                },
                &sink,
                VideoEncoder::Software,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("video sumber"), "{err}");
        let after = std::fs::read(root.join("proj-1").join(clip_filename(1, "Klip Satu"))).unwrap();
        assert_eq!(before, after);
        assert!(!root.join("proj-1").join("review.json").exists());

        // Batas tidak valid ditolak sebelum render.
        let bad = p
            .rerender(
                "clip-01",
                &RerenderRequest {
                    start_ms: 5000,
                    end_ms: 2000,
                    lines: vec![],
                },
                &sink,
                VideoEncoder::Software,
            )
            .await;
        assert!(matches!(bad, Err(TattaError::InvalidInput(_))));
        let _ = std::fs::remove_dir_all(root);
    }
}
