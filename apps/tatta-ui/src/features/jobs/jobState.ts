import type {
  CandidateInfo,
  JobEvent,
  StageName,
  StartJobRequest,
  TattaError,
} from "../../transport";

export const STAGES: readonly StageName[] = [
  "ingest",
  "prepare",
  "transcribe",
  "curate",
  "refine",
  "reframe",
  "render",
];

export const STAGE_LABEL: Record<StageName, string> = {
  ingest: "Impor",
  prepare: "Persiapan",
  transcribe: "Transkripsi",
  curate: "Kurasi Gemini",
  refine: "Penyelarasan",
  reframe: "Reframe 9:16",
  render: "Render",
};

/** Bobot kasar tiap stage untuk perkiraan progres keseluruhan (jumlah 100). */
const WEIGHT: Record<StageName, number> = {
  ingest: 5,
  prepare: 10,
  transcribe: 35,
  curate: 15,
  refine: 2,
  reframe: 8,
  render: 25,
};

/**
 * Progres stage 0–100. Reframe dan Render berjalan per klip dan persennya mengulang dari 0
 * untuk tiap klip; pesan berformat "… 2/3: judul" dipakai untuk menggabungkannya.
 */
export function stageFraction(stage: StageName, percent: number, message: string): number {
  const p = Math.min(100, Math.max(0, percent));
  if (stage === "reframe" || stage === "render") {
    const m = /(\d+)\/(\d+)/.exec(message);
    if (m) {
      const i = Number(m[1]);
      const n = Number(m[2]);
      if (n > 0 && i >= 1 && i <= n) return Math.min(100, ((i - 1 + p / 100) / n) * 100);
    }
  }
  return p;
}

/** Perkiraan progres keseluruhan 0–100 (tidak pernah mencapai 100 sebelum selesai). */
export function overallPercent(stage: StageName | null, fraction: number): number {
  if (stage === null) return 0;
  let done = 0;
  for (const s of STAGES) {
    if (s === stage) break;
    done += WEIGHT[s];
  }
  return Math.min(99, Math.round(done + (WEIGHT[stage] * fraction) / 100));
}

export type StageStatus = "pending" | "active" | "done";

export function stageStatus(stage: StageName, current: StageName | null): StageStatus {
  if (current === null) return "pending";
  const a = STAGES.indexOf(stage);
  const b = STAGES.indexOf(current);
  return a < b ? "done" : a === b ? "active" : "pending";
}

export type JobState =
  | { phase: "idle" }
  | {
      phase: "running";
      projectId: string | null;
      stage: StageName | null;
      /** Progres stage saat ini, 0–100. */
      fraction: number;
      message: string;
      cancelling: boolean;
    }
  | {
      phase: "finished";
      projectId: string;
      outputs: string[];
      candidates: CandidateInfo[];
    }
  | { phase: "failed"; projectId: string | null; error: TattaError }
  | { phase: "cancelled"; projectId: string | null };

export type JobAction =
  | { type: "submit" }
  | { type: "started"; projectId: string }
  | { type: "event"; event: JobEvent }
  | { type: "rejected"; error: TattaError }
  | { type: "cancelling" }
  | { type: "reset" };

export const initialJobState: JobState = { phase: "idle" };

export function jobReducer(state: JobState, action: JobAction): JobState {
  switch (action.type) {
    case "submit":
      return { phase: "running", projectId: null, stage: null, fraction: 0, message: "Memulai…", cancelling: false };
    case "started":
      return state.phase === "running" ? { ...state, projectId: action.projectId } : state;
    case "cancelling":
      return state.phase === "running" ? { ...state, cancelling: true } : state;
    case "rejected":
      return { phase: "failed", projectId: null, error: action.error };
    case "reset":
      return initialJobState;
    case "event": {
      const e = action.event;
      const projectId = state.phase === "running" ? state.projectId : null;
      switch (e.type) {
        case "progress":
          // Event yang datang setelah job berakhir (balapan dengan pembatalan) diabaikan.
          if (state.phase !== "running") return state;
          return {
            ...state,
            projectId: state.projectId ?? e.jobId,
            stage: e.stage,
            fraction: stageFraction(e.stage, e.percent, e.message),
            message: e.message,
          };
        case "finished":
          return { phase: "finished", projectId: e.projectId, outputs: e.outputs, candidates: e.candidates };
        case "failed":
          return { phase: "failed", projectId, error: e.error };
        case "cancelled":
          return { phase: "cancelled", projectId };
      }
    }
  }
}

/** Request untuk melanjutkan proyek yang sama dari checkpoint. */
export function resumeRequest(last: StartJobRequest, projectId: string): StartJobRequest {
  return { ...last, resumeProject: projectId };
}
