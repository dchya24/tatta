import { useState } from "react";
import { describeError, transport, type ClipView, type JobEvent } from "../../transport";
import { formatClock } from "../jobs/form";
import {
  draftProblem,
  formatSeconds,
  initialDraft,
  isDirty,
  nudgeBound,
  setLineText,
  toRequest,
  type ClipDraft,
} from "./draft";

interface Props {
  projectId: string;
  clip: ClipView;
  sourceDurationMs: number;
  hasTranscript: boolean;
  /** Dipanggil dengan klip terbaru setelah persetujuan atau render ulang. */
  onChange: (clip: ClipView) => void;
}

const STEPS = [-1000, -100, 100, 1000] as const;
const stepLabel = (ms: number) => `${ms > 0 ? "+" : "−"}${Math.abs(ms) / 1000} dtk`;

export function ClipCard({ projectId, clip, sourceDurationMs, hasTranscript, onChange }: Props) {
  const [draft, setDraft] = useState<ClipDraft>(() => initialDraft(clip));
  const [busy, setBusy] = useState<"approval" | "render" | null>(null);
  const [progress, setProgress] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState(0);
  // Pratinjau dimuat hanya saat diminta: bila plugin media webview tidak lengkap (mis. Linux tanpa
  // gst-plugins-good), elemen <video> bisa menjatuhkan seluruh tampilan, jadi jangan dibuat otomatis.
  const [previewOn, setPreviewOn] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);

  const dirty = isDirty(clip, draft);
  const problem = draftProblem(draft, sourceDurationMs);
  const url = clip.outputPath ? transport.mediaUrl(clip.outputPath, version) : "";

  const decide = async (approved: boolean | null) => {
    setBusy("approval");
    setError(null);
    try {
      await transport.setClipApproval(projectId, clip.id, approved);
      onChange({ ...clip, approved });
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(null);
    }
  };

  const rerender = async () => {
    setBusy("render");
    setError(null);
    setProgress("Menyiapkan…");
    try {
      const updated = await transport.rerenderClip(projectId, clip.id, toRequest(clip, draft), (e: JobEvent) => {
        if (e.type === "progress") setProgress(`${e.message} (${Math.round(e.percent)}%)`);
      });
      setDraft(initialDraft(updated));
      setVersion((v) => v + 1);
      onChange({ ...updated, approved: updated.approved ?? clip.approved });
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(null);
      setProgress(null);
    }
  };

  const working = busy !== null;
  const nudgeRow = (which: "start" | "end", label: string, value: number) => (
    <div className="trim__row">
      <span className="trim__label">{label}</span>
      <output className="trim__value" aria-label={`${label} klip`}>
        {formatSeconds(value)}
      </output>
      <div className="trim__buttons" role="group" aria-label={`Geser ${label.toLowerCase()}`}>
        {STEPS.map((d) => (
          <button
            key={d}
            type="button"
            aria-label={`${label} ${stepLabel(d)}`}
            onClick={() => setDraft((x) => nudgeBound(x, which, d, sourceDurationMs))}
            disabled={working}
          >
            {stepLabel(d)}
          </button>
        ))}
      </div>
    </div>
  );

  return (
    <article className={`clip clip--${clip.approved === true ? "approved" : clip.approved === false ? "rejected" : "pending"}`}>
      <header className="clip__head">
        <div>
          <h2>{clip.title}</h2>
          <p className="muted">
            Sumber {formatClock(clip.startMs)}–{formatClock(clip.endMs)} · {Math.round((clip.endMs - clip.startMs) / 1000)} dtk
            {clip.edited && " · disunting"}
          </p>
        </div>
        <span className="chip" title="Skor kurasi">{Math.round(clip.score * 100)}%</span>
      </header>

      <div className="clip__preview">
        {url && previewOn ? (
          <>
            <video
              key={version}
              controls
              preload="metadata"
              src={url}
              aria-label={`Pratinjau ${clip.title}`}
              onError={(e) => {
                const err = e.currentTarget.error;
                setPreviewError(`Pratinjau gagal dimuat (kode ${err?.code ?? "?"}${err?.message ? `: ${err.message}` : ""}).`);
              }}
              onLoadedMetadata={() => setPreviewError(null)}
            />
            {previewError && <p className="feedback--error" role="alert">{previewError}</p>}
          </>
        ) : url ? (
          <div className="placeholder">
            <button type="button" onClick={() => setPreviewOn(true)}>
              Muat pratinjau
            </button>
            <p className="muted">
              Linux: bila layar menjadi hitam, pasang plugin GStreamer (gst-plugins-good dan gst-libav).
            </p>
          </div>
        ) : (
          <p className="muted placeholder">
            {clip.outputPath ? "Pratinjau tidak tersedia di mode ini." : "Klip belum dirender."}
          </p>
        )}
      </div>

      <p className="clip__reason">{clip.reason}</p>

      <div className="decide" role="group" aria-label="Keputusan">
        <button type="button" aria-pressed={clip.approved === true} className={clip.approved === true ? "primary" : ""} onClick={() => void decide(clip.approved === true ? null : true)} disabled={working}>
          Setujui
        </button>
        <button type="button" aria-pressed={clip.approved === false} className={clip.approved === false ? "danger danger--on" : "danger"} onClick={() => void decide(clip.approved === false ? null : false)} disabled={working}>
          Tolak
        </button>
      </div>

      <details className="editor">
        <summary>Sunting batas dan subtitle</summary>
        <div className="trim">
          {nudgeRow("start", "Awal", draft.startMs)}
          {nudgeRow("end", "Akhir", draft.endMs)}
          <p className="muted">
            Durasi {formatSeconds(draft.endMs - draft.startMs)}
            {(draft.startMs !== clip.originalStartMs || draft.endMs !== clip.originalEndMs) && (
              <>
                {" · "}
                <button type="button" className="link" onClick={() => setDraft((d) => ({ ...d, startMs: clip.originalStartMs, endMs: clip.originalEndMs }))} disabled={working}>
                  kembalikan batas asli
                </button>
              </>
            )}
          </p>
        </div>

        <div className="captions">
          <h3>Teks subtitle</h3>
          {!hasTranscript ? (
            <p className="muted">Tidak ada transkrip untuk proyek ini, jadi subtitle tidak dibakar.</p>
          ) : clip.lines.length === 0 ? (
            <p className="muted">Tidak ada ucapan terdeteksi dalam rentang ini.</p>
          ) : (
            <ul className="captions__list">
              {clip.lines.map((l) => (
                <li key={l.index}>
                  <label htmlFor={`${clip.id}-line-${l.index}`} className="muted">
                    {formatSeconds(l.startMs)}
                  </label>
                  <input
                    id={`${clip.id}-line-${l.index}`}
                    value={draft.lineText[l.index] ?? l.text}
                    maxLength={200}
                    disabled={working}
                    onChange={(e) => setDraft((d) => setLineText(d, l.index, e.target.value))}
                  />
                </li>
              ))}
            </ul>
          )}
          <small className="muted">Waktu tiap kata dipertahankan; menambah atau mengurangi kata membagi ulang waktunya dalam baris.</small>
        </div>

        <div className="row actions">
          <button type="button" className="primary" onClick={() => void rerender()} disabled={!dirty || problem !== null || working}>
            {busy === "render" ? "Merender…" : "Terapkan dan render ulang"}
          </button>
          {dirty && !working && (
            <button type="button" onClick={() => setDraft(initialDraft(clip))}>
              Batalkan perubahan
            </button>
          )}
        </div>
        <p className="muted" role="status" aria-live="polite">
          {progress ?? problem ?? ""}
        </p>
      </details>

      {error && (
        <p className="feedback--error" role="alert">
          {error}
        </p>
      )}
    </article>
  );
}
