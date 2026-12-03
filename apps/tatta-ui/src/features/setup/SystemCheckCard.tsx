import { useCallback, useEffect, useState } from "react";
import { describeError, transport, type SystemCheck } from "../../transport";
import { summaryText } from "./check";

/** Daftar hasil pemeriksaan sistem dengan perintah pemasangan dan tombol periksa ulang. */
export function SystemCheckCard({
  title = "Pemeriksaan sistem",
  onResult,
}: {
  title?: string;
  /** Dipanggil setiap hasil baru (mis. agar halaman Klip membuka blokir). */
  onResult?: (c: SystemCheck) => void;
}) {
  const [check, setCheck] = useState<SystemCheck | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  const [copied, setCopied] = useState(false);

  const run = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      const c = await transport.systemCheck();
      setCheck(c);
      onResult?.(c);
    } catch (e) {
      setError(describeError(e));
    } finally {
      setBusy(false);
    }
  }, [onResult]);

  useEffect(() => {
    void run();
  }, [run]);

  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      setCopied(false);
    }
  };

  return (
    <section className="card" aria-labelledby="syscheck-title">
      <h1 id="syscheck-title">{title}</h1>
      {error && (
        <p className="feedback--error" role="alert">
          {error}
        </p>
      )}
      {!check && busy && <p className="muted">Memeriksa…</p>}
      {check && (
        <>
          <p className="muted" role="status">
            {summaryText(check)}
          </p>
          <ul className="syscheck">
            {check.items.map((i) => (
              <li key={i.id} className={i.ok ? "syscheck__ok" : i.required ? "syscheck__bad" : "syscheck__warn"}>
                <span aria-hidden="true">{i.ok ? "✓" : i.required ? "✕" : "!"}</span>
                <div>
                  <strong>{i.label}</strong>
                  {!i.ok && (
                    <p className="muted">
                      {i.required ? "Wajib. " : "Opsional. "}
                      {i.impact}
                    </p>
                  )}
                </div>
              </li>
            ))}
          </ul>
          {check.installCommand && (
            <div className="syscheck__fix">
              <p className="muted">Pasang yang kurang:</p>
              <code className="path">{check.installCommand}</code>
              <div className="row actions">
                <button type="button" onClick={() => void copy(check.installCommand ?? "")}>
                  {copied ? "Tersalin" : "Salin perintah"}
                </button>
              </div>
            </div>
          )}
        </>
      )}
      <div className="row actions">
        <button type="button" className="primary" onClick={() => void run()} disabled={busy}>
          {busy ? "Memeriksa…" : "Periksa ulang"}
        </button>
      </div>
    </section>
  );
}
