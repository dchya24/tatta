import { useCallback, useEffect, useState, type FormEvent } from "react";
import { describeError, transport, type ModelInfo, type SettingsStatus } from "../../transport";
import { SystemCheckCard } from "../setup/SystemCheckCard";

type Busy = "load" | "save" | "clear" | "test" | null;
type Feedback = { tone: "ok" | "error" | "info"; text: string } | null;

export function Settings() {
  const [status, setStatus] = useState<SettingsStatus | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [keyInput, setKeyInput] = useState("");
  const [busy, setBusy] = useState<Busy>("load");
  const [feedback, setFeedback] = useState<Feedback>(null);

  const refresh = useCallback(async () => {
    const s = await transport.settingsStatus();
    setStatus(s);
    if (s.hasKey) {
      try {
        setModels(await transport.listModels());
      } catch (e) {
        setModels([]);
        setFeedback({ tone: "error", text: `Gagal memuat daftar model. ${describeError(e)}` });
      }
    } else {
      setModels([]);
    }
  }, []);

  useEffect(() => {
    refresh()
      .catch((e) => setFeedback({ tone: "error", text: describeError(e) }))
      .finally(() => setBusy(null));
  }, [refresh]);

  const run = async (kind: Exclude<Busy, null>, fn: () => Promise<void>) => {
    setBusy(kind);
    setFeedback(null);
    try {
      await fn();
    } catch (e) {
      setFeedback({ tone: "error", text: describeError(e) });
    } finally {
      setBusy(null);
    }
  };

  const onSave = (ev: FormEvent) => {
    ev.preventDefault();
    if (!keyInput.trim()) return;
    void run("save", async () => {
      await transport.saveApiKey(keyInput);
      setKeyInput("");
      await refresh();
      setFeedback({ tone: "ok", text: "API key disimpan di keychain sistem." });
    });
  };

  const onClear = () =>
    void run("clear", async () => {
      await transport.clearApiKey();
      await refresh();
      setFeedback({ tone: "info", text: "API key dihapus dari keychain." });
    });

  const onTest = () =>
    void run("test", async () => {
      if (!status) return;
      const info = await transport.testConnection(status.model);
      setFeedback({ tone: "ok", text: `Koneksi OK. Model ${info.model} menjawab dalam ${info.latencyMs} ms.` });
    });

  const onModel = (model: string) =>
    void run("load", async () => {
      await transport.setModel(model);
      setStatus(await transport.settingsStatus());
    });

  const working = busy !== null;
  // Tanpa daftar (belum ada key) cukup tampilkan model terpilih; jika daftar ada tetapi tidak
  // memuat model terpilih (mis. model sudah dicabut), tandai agar pengguna menggantinya.
  const selectable: ModelInfo[] = !status
    ? []
    : models.length === 0
      ? [{ id: status.model, displayName: status.model }]
      : models.some((m) => m.id === status.model)
        ? models
        : [{ id: status.model, displayName: `${status.model} (tidak tersedia)` }, ...models];

  return (
    <>
    <section className="card" aria-labelledby="settings-title">
      <h1 id="settings-title">Pengaturan Gemini</h1>
      <p className="muted">
        Tatta memakai API key Gemini milik Anda (BYOK). Key disimpan di keychain sistem operasi dan tidak pernah
        ditampilkan kembali.
      </p>

      <p className="status" data-has-key={status?.hasKey ?? false}>
        {status === null ? "Memuat…" : status.hasKey ? "API key tersimpan" : "API key belum diatur"}
      </p>

      <form onSubmit={onSave} className="field">
        <label htmlFor="api-key">{status?.hasKey ? "Ganti API key" : "API key"}</label>
        <div className="row">
          <input
            id="api-key"
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder="Tempel API key dari Google AI Studio"
            value={keyInput}
            onChange={(e) => setKeyInput(e.target.value)}
            disabled={working}
          />
          <button type="submit" className="primary" disabled={working || !keyInput.trim()}>
            {busy === "save" ? "Menyimpan…" : "Simpan"}
          </button>
        </div>
      </form>

      <div className="field">
        <label htmlFor="model">Model</label>
        <select
          id="model"
          value={status?.model ?? ""}
          onChange={(e) => onModel(e.target.value)}
          disabled={working || !status?.hasKey}
        >
          {selectable.map((m) => (
            <option key={m.id} value={m.id}>
              {m.displayName}
            </option>
          ))}
        </select>
        {!status?.hasKey && <small className="muted">Daftar model muncul setelah API key disimpan.</small>}
      </div>

      <div className="row actions">
        <button type="button" onClick={onTest} disabled={working || !status?.hasKey}>
          {busy === "test" ? "Menguji…" : "Uji koneksi"}
        </button>
        <button type="button" className="danger" onClick={onClear} disabled={working || !status?.hasKey}>
          Hapus key
        </button>
      </div>

      <p className={`feedback feedback--${feedback?.tone ?? "none"}`} role="status" aria-live="polite">
        {feedback?.text ?? ""}
      </p>
    </section>
    <SystemCheckCard level={2} />
    </>
  );
}
