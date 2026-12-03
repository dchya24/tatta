import { useCallback, useEffect, useState } from "react";
import { describeError, transport, type SystemCheck } from "../../transport";
import { summaryText } from "./check";

/** Daftar hasil pemeriksaan sistem dengan perintah pemasangan dan tombol periksa ulang. */
export function SystemCheckCard({
  title = "Pemeriksaan sistem",
  level = 1,
  onResult,
}: {
  title?: string;
  /** Tingkat judul: 2 bila kartu tampil di bawah halaman yang sudah punya `h1` (satu `h1` per layar). */
  level?: 1 | 2;
  /** Dipanggil setiap hasil baru (mis. agar halaman Klip membuka blokir). */
  onResult?: (c: SystemCheck) => void;
}) {
  const [check, setCheck] = useState<SystemCheck | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  const [copied, setCopied] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateNote, setUpdateNote] = useState<{ ok: boolean; text: string } | null>(null);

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

  const updateYtdlp = async () => {
    setUpdating(true);
    setUpdateNote(null);
    try {
      const v = await transport.updateYtdlp();
      setUpdateNote({ ok: true, text: `yt-dlp diperbarui ke ${v}.` });
      await run();
    } catch (e) {
      setUpdateNote({ ok: false, text: describeError(e) });
    } finally {
      setUpdating(false);
    }
  };

  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      setCopied(false);
    }
  };

  const Heading = level === 2 ? "h2" : "h1";
  return (
    <section className="card" aria-labelledby="syscheck-title">
      <Heading id="syscheck-title">{title}</Heading>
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
                  {i.ok && i.version && <span className="muted"> · versi {i.version}</span>}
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
      {check && (
        <div className="syscheck__fix">
          <p className="muted">
            yt-dlp perlu diperbarui berkala agar impor YouTube tetap jalan. Pembaruan mengunduh rilis resmi dari
            GitHub dan memverifikasi checksum-nya; hanya berjalan saat Anda menekan tombol ini.
          </p>
          <div className="row actions">
            <button type="button" onClick={() => void updateYtdlp()} disabled={updating || busy}>
              {updating ? "Memperbarui…" : "Perbarui yt-dlp"}
            </button>
          </div>
          {updateNote && (
            <p className={updateNote.ok ? "feedback--ok" : "feedback--error"} role={updateNote.ok ? "status" : "alert"}>
              {updateNote.text}
            </p>
          )}
        </div>
      )}
      <div className="row actions">
        <button type="button" className="primary" onClick={() => void run()} disabled={busy}>
          {busy ? "Memeriksa…" : "Periksa ulang"}
        </button>
      </div>
    </section>
  );
}
