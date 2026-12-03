import { describeError } from "../../transport";
import { looksLikeYtdlpFailure } from "../setup/check";
import { formatClock } from "./form";
import { overallPercent, STAGE_LABEL, STAGES, stageStatus, type JobState } from "./jobState";

type Running = Extract<JobState, { phase: "running" }>;
type Finished = Extract<JobState, { phase: "finished" }>;

export function RunningPanel({ state, onCancel }: { state: Running; onCancel: () => void }) {
  const overall = overallPercent(state.stage, state.fraction);
  return (
    <section className="card" aria-labelledby="job-title">
      <h1 id="job-title">Memproses…</h1>
      <div
        className="bar"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={overall}
        aria-label="Progres keseluruhan"
      >
        <div className="bar__fill" style={{ width: `${overall}%` }} />
      </div>
      <p className="muted" aria-live="polite">
        {overall}% · {state.cancelling ? "Membatalkan…" : state.message}
      </p>
      <ol className="stages">
        {STAGES.map((s) => {
          const st = stageStatus(s, state.stage);
          return (
            <li key={s} className={`stage stage--${st}`} aria-current={st === "active" ? "step" : undefined}>
              <span className="stage__mark" aria-hidden="true">
                {st === "done" ? "✓" : st === "active" ? "●" : "○"}
              </span>
              {STAGE_LABEL[s]}
              {st === "active" && state.stage !== null && <span className="muted"> {Math.round(state.fraction)}%</span>}
            </li>
          );
        })}
      </ol>
      <div className="row actions">
        <button type="button" className="danger" onClick={onCancel} disabled={state.cancelling}>
          {state.cancelling ? "Membatalkan…" : "Batalkan"}
        </button>
      </div>
    </section>
  );
}

export function FinishedPanel({
  state,
  onNew,
  onReview,
}: {
  state: Finished;
  onNew: () => void;
  onReview: () => void;
}) {
  return (
    <section className="card" aria-labelledby="done-title">
      <h1 id="done-title">Selesai: {state.outputs.length} klip</h1>
      <ul className="results">
        {state.candidates.map((c, i) => (
          <li key={c.id} className="result">
            <div className="result__head">
              <strong>{c.title}</strong>
              <span className="chip">{Math.round(c.score * 100)}%</span>
            </div>
            <div className="muted">
              {formatClock(c.startMs)}–{formatClock(c.endMs)} · {Math.round((c.endMs - c.startMs) / 1000)} dtk
            </div>
            <p>{c.reason}</p>
            <code className="path">{state.outputs[i] ?? "(file tidak ditemukan)"}</code>
          </li>
        ))}
      </ul>
      <div className="row actions">
        <button type="button" className="primary" onClick={onReview}>
          Tinjau klip
        </button>
        <button type="button" onClick={onNew}>
          Klip baru
        </button>
      </div>
    </section>
  );
}

export function FailedPanel({
  error,
  canResume,
  onResume,
  onBack,
  onOpenSettings,
}: {
  error: Parameters<typeof describeError>[0];
  canResume: boolean;
  onResume: () => void;
  onBack: () => void;
  onOpenSettings?: () => void;
}) {
  return (
    <section className="card" aria-labelledby="fail-title">
      <h1 id="fail-title">Job gagal</h1>
      <p className="feedback--error" role="alert">
        {describeError(error)}
      </p>
      {looksLikeYtdlpFailure(error) && (
        <p className="muted">
          Impor URL gagal. yt-dlp mungkin usang terhadap perubahan YouTube; perbarui di Pengaturan, lalu coba lagi.
          {onOpenSettings && (
            <>
              {" "}
              <button type="button" className="link" onClick={onOpenSettings}>
                Buka Pengaturan
              </button>
            </>
          )}
        </p>
      )}
      {canResume && (
        <p className="muted">Hasil tahap yang sudah selesai tersimpan; melanjutkan tidak mengulangnya.</p>
      )}
      <div className="row actions">
        {canResume && (
          <button type="button" className="primary" onClick={onResume}>
            Lanjutkan
          </button>
        )}
        <button type="button" onClick={onBack}>
          Kembali
        </button>
      </div>
    </section>
  );
}

export function CancelledPanel({
  canResume,
  onResume,
  onBack,
}: {
  canResume: boolean;
  onResume: () => void;
  onBack: () => void;
}) {
  return (
    <section className="card" aria-labelledby="cancel-title">
      <h1 id="cancel-title">Dibatalkan</h1>
      <p className="muted">Job dihentikan. Anda bisa melanjutkannya dari tahap terakhir yang selesai.</p>
      <div className="row actions">
        {canResume && (
          <button type="button" className="primary" onClick={onResume}>
            Lanjutkan
          </button>
        )}
        <button type="button" onClick={onBack}>
          Klip baru
        </button>
      </div>
    </section>
  );
}
