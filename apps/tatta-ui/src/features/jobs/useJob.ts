import { useCallback, useReducer, useRef } from "react";
import { toTattaError, transport, type StartJobRequest } from "../../transport";
import { initialJobState, jobReducer, resumeRequest } from "./jobState";

/** Menghubungkan reducer job dengan transport: mulai, batal, lanjutkan. */
export function useJob() {
  const [state, dispatch] = useReducer(jobReducer, initialJobState);
  const lastRequest = useRef<StartJobRequest | null>(null);

  const start = useCallback(async (request: StartJobRequest) => {
    lastRequest.current = request;
    dispatch({ type: "submit" });
    try {
      const started = await transport.startJob(request, (event) => dispatch({ type: "event", event }));
      dispatch({ type: "started", projectId: started.projectId });
    } catch (e) {
      dispatch({ type: "rejected", error: toTattaError(e) });
    }
  }, []);

  const projectId = state.phase === "idle" ? null : state.projectId;

  const cancel = useCallback(async () => {
    if (projectId === null) return;
    dispatch({ type: "cancelling" });
    try {
      await transport.cancelJob(projectId);
    } catch (e) {
      dispatch({ type: "rejected", error: toTattaError(e) });
    }
  }, [projectId]);

  const canResume = projectId !== null && lastRequest.current !== null;
  const resume = useCallback(async () => {
    if (projectId === null || lastRequest.current === null) return;
    await start(resumeRequest(lastRequest.current, projectId));
  }, [projectId, start]);

  const reset = useCallback(() => dispatch({ type: "reset" }), []);

  return { state, start, cancel, resume, reset, canResume };
}
