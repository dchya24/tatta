import { useState } from "react";
import { HistoryPage } from "./features/history/HistoryPage";
import { JobPage } from "./features/jobs/JobPage";
import { Settings } from "./features/settings/Settings";

type Tab = "clips" | "history" | "settings";

export function App() {
  const [tab, setTab] = useState<Tab>("clips");
  const tabs: { id: Tab; label: string }[] = [
    { id: "clips", label: "Klip" },
    { id: "history", label: "Riwayat" },
    { id: "settings", label: "Pengaturan" },
  ];
  return (
    <div className="shell">
      <header className="shell__header">
        <span className="brand">
          <img src="/favicon.svg" alt="" width={22} height={22} />
          Tatta
        </span>
        <nav className="tabs" aria-label="Navigasi utama">
          {tabs.map((t) => (
            <button
              key={t.id}
              type="button"
              className={tab === t.id ? "tab tab--on" : "tab"}
              aria-current={tab === t.id ? "page" : undefined}
              onClick={() => setTab(t.id)}
            >
              {t.label}
            </button>
          ))}
        </nav>
      </header>
      <main className="shell__main">
        {/* Keduanya tetap terpasang agar job yang berjalan tidak hilang saat berpindah tab. */}
        <div hidden={tab !== "clips"}>
          <JobPage active={tab === "clips"} onOpenSettings={() => setTab("settings")} />
        </div>
        <div hidden={tab !== "history"}>
          <HistoryPage active={tab === "history"} />
        </div>
        <div hidden={tab !== "settings"}>
          <Settings />
        </div>
      </main>
    </div>
  );
}
