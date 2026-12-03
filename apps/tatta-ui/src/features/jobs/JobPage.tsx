import { useCallback, useEffect, useState } from "react";
import { transport, type SettingsStatus, type SystemCheck, type ToolsStatus } from "../../transport";
import { SystemCheckCard } from "../setup/SystemCheckCard";
import { NewJob } from "./NewJob";
import { CancelledPanel, FailedPanel, FinishedPanel, RunningPanel } from "./JobProgress";
import { ReviewPage } from "../review/ReviewPage";
import { useJob } from "./useJob";

/** `active` = tab sedang tampil; status key/alat dimuat ulang tiap kali tab menjadi aktif. */
export function JobPage({ active, onOpenSettings }: { active: boolean; onOpenSettings: () => void }) {
  const { state, start, cancel, resume, reset, canResume } = useJob();
  const [settings, setSettings] = useState<SettingsStatus | null>(null);
  const [tools, setTools] = useState<ToolsStatus | null>(null);
  const [reviewing, setReviewing] = useState(false);
  // `null` = belum diperiksa; saat tidak siap, layar Persiapan menggantikan form.
  const [system, setSystem] = useState<SystemCheck | null>(null);
  const onSystem = useCallback((c: SystemCheck) => setSystem(c), []);

  useEffect(() => {
    if (!active || state.phase !== "idle") return;
    transport.settingsStatus().then(setSettings).catch(() => setSettings(null));
    transport.toolsStatus().then(setTools).catch(() => setTools(null));
    transport.systemCheck().then(setSystem).catch(() => setSystem(null));
  }, [active, state.phase]);

  switch (state.phase) {
    case "running":
      return <RunningPanel state={state} onCancel={() => void cancel()} />;
    case "finished":
      return reviewing ? (
        <ReviewPage projectId={state.projectId} onBack={() => setReviewing(false)} />
      ) : (
        <FinishedPanel
          state={state}
          onNew={() => {
            setReviewing(false);
            reset();
          }}
          onReview={() => setReviewing(true)}
        />
      );
    case "failed":
      return (
        <FailedPanel
          error={state.error}
          canResume={canResume}
          onResume={() => void resume()}
          onBack={reset}
          onOpenSettings={onOpenSettings}
        />
      );
    case "cancelled":
      return <CancelledPanel canResume={canResume} onResume={() => void resume()} onBack={reset} />;
    case "idle":
      if (system && !system.ready) {
        return <SystemCheckCard title="Persiapan" onResult={onSystem} />;
      }
      if (settings && !settings.hasKey) {
        return (
          <section className="card">
            <h1>API key belum diatur</h1>
            <p className="muted">Tatta butuh API key Gemini untuk memilih klip terbaik.</p>
            <div className="row actions">
              <button type="button" className="primary" onClick={onOpenSettings}>
                Buka Pengaturan
              </button>
            </div>
          </section>
        );
      }
      return <NewJob tools={tools} onStart={(r) => void start(r)} />;
  }
}
