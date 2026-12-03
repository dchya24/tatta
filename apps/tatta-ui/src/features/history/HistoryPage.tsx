import { useEffect, useState } from "react";
import { describeError, transport, type ProjectSummary } from "../../transport";
import { formatClock } from "../jobs/form";
import { ReviewPage } from "../review/ReviewPage";

const dateFmt = new Intl.DateTimeFormat("id-ID", { dateStyle: "medium", timeStyle: "short" });

export function HistoryPage({ active }: { active: boolean }) {
  const [items, setItems] = useState<ProjectSummary[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);

  // Muat ulang setiap kali tab dibuka dan saat kembali dari review (jumlah disetujui berubah).
  useEffect(() => {
    if (!active || open) return;
    let alive = true;
    transport
      .listProjects()
      .then((l) => {
        if (!alive) return;
        setItems(l);
        setError(null);
      })
      .catch((e) => alive && setError(describeError(e)));
    return () => {
      alive = false;
    };
  }, [active, open]);

  if (open) return <ReviewPage projectId={open} onBack={() => setOpen(null)} />;

  return (
    <section aria-labelledby="history-title">
      <h1 id="history-title">Riwayat proyek</h1>
      {error && (
        <p className="feedback--error" role="alert">
          {error}
        </p>
      )}
      {!error && items === null && <p className="muted">Memuat riwayat…</p>}
      {items?.length === 0 && <p className="muted">Belum ada proyek. Buat klip pertama di tab Klip.</p>}
      <ul className="history">
        {items?.map((p) => (
          <li key={p.projectId} className="card history__item">
            <div>
              <strong>{p.title}</strong>
              <p className="muted">
                {dateFmt.format(new Date(p.createdMs))} · video {formatClock(p.sourceDurationMs)}
                {p.ready
                  ? ` · ${p.clipCount} klip · ${p.approvedCount} disetujui`
                  : " · belum selesai (gagal atau dibatalkan)"}
              </p>
            </div>
            <button
              type="button"
              disabled={!p.ready}
              title={p.ready ? undefined : "Job ini belum menghasilkan klip (gagal atau dibatalkan)."}
              onClick={() => setOpen(p.projectId)}
            >
              Buka
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
