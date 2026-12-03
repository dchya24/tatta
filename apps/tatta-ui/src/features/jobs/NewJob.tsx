import { useState } from "react";
import { describeError, transport, type StartJobRequest, type ToolsStatus } from "../../transport";
import {
  buildRequest,
  defaultForm,
  fileName,
  LANGUAGES,
  SUBTITLE_PRESETS,
  toolBlocker,
  validateForm,
  type JobForm,
} from "./form";

interface Props {
  tools: ToolsStatus | null;
  onStart: (request: StartJobRequest) => void;
}

function ToolChips({ tools, sourceKind }: { tools: ToolsStatus | null; sourceKind: JobForm["sourceKind"] }) {
  if (!tools) return null;
  const transcription = tools.whisperBinary && tools.whisperModel;
  const items: { ok: boolean; label: string; hint?: string }[] = [
    { ok: tools.ffmpeg && tools.ffprobe, label: "FFmpeg", hint: "FFmpeg dan ffprobe wajib ada di PATH." },
    {
      ok: transcription,
      label: "Transkripsi",
      hint: "Tanpa whisper.cpp dan modelnya, job tetap jalan tetapi tanpa subtitle.",
    },
    ...(sourceKind === "url"
      ? [{ ok: tools.ytdlp, label: "yt-dlp", hint: "Dibutuhkan untuk mengimpor URL YouTube." }]
      : []),
  ];
  return (
    <ul className="chips" aria-label="Status alat">
      {items.map((i) => (
        <li key={i.label} className={`chip ${i.ok ? "chip--ok" : "chip--warn"}`} title={i.ok ? undefined : i.hint}>
          {i.ok ? "✓" : "!"} {i.label}
        </li>
      ))}
    </ul>
  );
}

export function NewJob({ tools, onStart }: Props) {
  const [form, setForm] = useState<JobForm>(defaultForm);
  const [picking, setPicking] = useState(false);
  const [pickError, setPickError] = useState<string | null>(null);
  const set = <K extends keyof JobForm>(key: K, value: JobForm[K]) => setForm((f) => ({ ...f, [key]: value }));

  const problem = validateForm(form);
  const blocker = toolBlocker(form.sourceKind, tools);

  const pick = async () => {
    setPicking(true);
    setPickError(null);
    try {
      const path = await transport.pickVideo();
      if (path) set("path", path);
    } catch (e) {
      setPickError(describeError(e));
    } finally {
      setPicking(false);
    }
  };

  const num = (key: "clipCount" | "minClipSecs" | "maxClipSecs") => (e: React.ChangeEvent<HTMLInputElement>) =>
    set(key, e.target.value === "" ? Number.NaN : Number(e.target.value));

  return (
    <form
      className="card"
      onSubmit={(e) => {
        e.preventDefault();
        if (!problem && !blocker) onStart(buildRequest(form));
      }}
    >
      <h1>Klip baru</h1>
      <p className="muted">Pilih video panjang; Tatta mencari momen terbaik dan membuatnya jadi klip vertikal 9:16.</p>
      <ToolChips tools={tools} sourceKind={form.sourceKind} />

      <fieldset className="field">
        <legend>Sumber video</legend>
        <div className="segmented" role="radiogroup" aria-label="Jenis sumber">
          {(["file", "url"] as const).map((k) => (
            <button
              key={k}
              type="button"
              role="radio"
              aria-checked={form.sourceKind === k}
              className={form.sourceKind === k ? "seg seg--on" : "seg"}
              onClick={() => set("sourceKind", k)}
            >
              {k === "file" ? "File di komputer" : "URL YouTube"}
            </button>
          ))}
        </div>
        {form.sourceKind === "file" ? (
          <div className="row">
            <input readOnly aria-label="File terpilih" value={form.path ? fileName(form.path) : ""} placeholder="Belum ada file" title={form.path} />
            <button type="button" onClick={pick} disabled={picking}>
              {picking ? "Membuka…" : "Pilih file…"}
            </button>
          </div>
        ) : (
          <input
            type="url"
            aria-label="URL YouTube"
            placeholder="https://www.youtube.com/watch?v=…"
            value={form.url}
            onChange={(e) => set("url", e.target.value)}
          />
        )}
        {form.sourceKind === "url" && (
          <small className="muted">Gunakan hanya video milik Anda atau yang berlisensi memadai; unduhan atas tanggung jawab Anda.</small>
        )}
        {pickError && <small className="feedback--error">{pickError}</small>}
      </fieldset>

      <div className="grid">
        <div className="field">
          <label htmlFor="clip-count">Jumlah klip</label>
          <input id="clip-count" type="number" min={1} max={10} value={Number.isNaN(form.clipCount) ? "" : form.clipCount} onChange={num("clipCount")} />
        </div>
        <div className="field">
          <label htmlFor="min-secs">Durasi min (detik)</label>
          <input id="min-secs" type="number" min={1} value={Number.isNaN(form.minClipSecs) ? "" : form.minClipSecs} onChange={num("minClipSecs")} />
        </div>
        <div className="field">
          <label htmlFor="max-secs">Durasi maks (detik)</label>
          <input id="max-secs" type="number" min={2} max={600} value={Number.isNaN(form.maxClipSecs) ? "" : form.maxClipSecs} onChange={num("maxClipSecs")} />
        </div>
        <div className="field">
          <label htmlFor="lang">Bahasa ucapan</label>
          <select id="lang" value={form.language} onChange={(e) => set("language", e.target.value)}>
            {LANGUAGES.map((l) => (
              <option key={l.id} value={l.id}>
                {l.label}
              </option>
            ))}
          </select>
        </div>
      </div>

      <div className="field">
        <label htmlFor="sub-style">Gaya subtitle</label>
        <select id="sub-style" value={form.subtitleStyle} onChange={(e) => set("subtitleStyle", e.target.value as JobForm["subtitleStyle"])}>
          {SUBTITLE_PRESETS.map((p) => (
            <option key={p.id} value={p.id}>
              {p.label}
            </option>
          ))}
        </select>
      </div>

      <div className="field">
        <label htmlFor="instr">Instruksi tambahan (opsional)</label>
        <textarea id="instr" rows={3} maxLength={1000} placeholder="Mis. fokus pada bagian lucu atau yang berisi tips praktis" value={form.instructions} onChange={(e) => set("instructions", e.target.value)} />
      </div>

      <div className="row actions">
        <button type="submit" className="primary" disabled={problem !== null || blocker !== null}>
          Mulai
        </button>
        <span className={blocker ? "feedback--error" : "muted"} role="status">
          {blocker ?? (form.path || form.url || form.sourceKind === "url" ? (problem ?? "") : "")}
        </span>
      </div>
    </form>
  );
}
