import { useCallback, useEffect, useState } from "react";
import { describeError, transport, type ClipView, type ProjectView } from "../../transport";
import { ClipCard } from "./ClipCard";
import { approvalSummary } from "./draft";

export function ReviewPage({ projectId, onBack }: { projectId: string; onBack: () => void }) {
  const [project, setProject] = useState<ProjectView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);
  const [exportNote, setExportNote] = useState<{ ok: boolean; text: string } | null>(null);

  useEffect(() => {
    let alive = true;
    transport
      .openProject(projectId)
      .then((p) => alive && setProject(p))
      .catch((e) => alive && setError(describeError(e)));
    return () => {
      alive = false;
    };
  }, [projectId]);

  const update = useCallback((clip: ClipView) => {
    setProject((p) => (p ? { ...p, clips: p.clips.map((c) => (c.id === clip.id ? clip : c)) } : p));
  }, []);

  const exportApproved = async () => {
    setExporting(true);
    setExportNote(null);
    try {
      const r = await transport.exportApproved(projectId);
      if (r) setExportNote({ ok: true, text: `${r.files.length} klip diekspor ke ${r.dir}` });
    } catch (e) {
      setExportNote({ ok: false, text: describeError(e) });
    } finally {
      setExporting(false);
    }
  };

  if (error) {
    return (
      <section className="card">
        <h1>Tidak bisa membuka proyek</h1>
        <p className="feedback--error" role="alert">
          {error}
        </p>
        <div className="row actions">
          <button type="button" onClick={onBack}>
            Kembali
          </button>
        </div>
      </section>
    );
  }
  if (!project) return <p className="muted">Memuat proyek…</p>;

  const s = approvalSummary(project.clips);
  return (
    <section aria-labelledby="review-title">
      <header className="review__head">
        <div>
          <h1 id="review-title">Tinjau klip</h1>
          <p className="muted">
            {project.title} · {s.approved} disetujui · {s.rejected} ditolak · {s.pending} menunggu
          </p>
        </div>
        <div className="row actions">
          <button
            type="button"
            onClick={exportApproved}
            disabled={exporting || s.approved === 0}
            title={s.approved === 0 ? "Setujui minimal satu klip dulu" : undefined}
          >
            {exporting ? "Mengekspor…" : `Ekspor yang disetujui (${s.approved})`}
          </button>
          <button type="button" onClick={onBack}>
            Kembali
          </button>
        </div>
      </header>
      {exportNote && (
        <p
          className={exportNote.ok ? "feedback--ok" : "feedback--error"}
          role={exportNote.ok ? "status" : "alert"}
        >
          {exportNote.text}
        </p>
      )}
      <div className="clips">
        {project.clips.map((c) => (
          <ClipCard
            key={c.id}
            projectId={project.projectId}
            clip={c}
            sourceDurationMs={project.sourceDurationMs}
            hasTranscript={project.hasTranscript}
            onChange={update}
          />
        ))}
      </div>
    </section>
  );
}
