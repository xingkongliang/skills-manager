/* eslint-disable react-refresh/only-export-components */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { listen } from "@tauri-apps/api/event";
import {
  AI_TASK_UPDATED_EVENT,
  cancelAiTask,
  getAiTask,
  startAiOrganization,
  type AiTaskSnapshot,
} from "../lib/tauri";

export type AiTaskContextValue = {
  task: AiTaskSnapshot | null;
  loading: boolean;
  loadError: string | null;
  subscribeError: string | null;
  actionError: string | null;
  refresh: () => Promise<void>;
  retry: () => void;
  start: (force: boolean) => Promise<void>;
  cancel: () => Promise<void>;
};

const AiTaskContext = createContext<AiTaskContextValue | null>(null);

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function AiTaskProvider({ children }: { children: ReactNode }) {
  const [task, setTask] = useState<AiTaskSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [subscribeError, setSubscribeError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [retryToken, setRetryToken] = useState(0);

  // Bumped by every pushed event. A request response is only applied when no
  // event arrived after the request was issued, so a late response cannot roll
  // the task back to an older event snapshot.
  const eventVersionRef = useRef(0);
  // Monotonic per-request sequence. A response is only applied when its request
  // is newer than the last applied response, so an older concurrent request
  // cannot overwrite a newer one.
  const requestSeqRef = useRef(0);
  const lastAppliedRequestRef = useRef(0);
  // Latest refresh id owns the loading flag; older refreshes cannot clear it.
  const refreshSeqRef = useRef(0);
  // Highest backend snapshot revision applied, so labels/events arriving out
  // of order cannot roll the UI back to a previous task state.
  const currentRevisionRef = useRef(-1);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const applySnapshot = useCallback(
    (seq: number, versionAtRequest: number, snapshot: AiTaskSnapshot): boolean => {
      if (!mountedRef.current) return false;
      if (eventVersionRef.current !== versionAtRequest) return false;
      if (seq <= lastAppliedRequestRef.current) return false;
      if (snapshot.revision < currentRevisionRef.current) return false;
      lastAppliedRequestRef.current = seq;
      currentRevisionRef.current = snapshot.revision;
      setTask(snapshot);
      setLoadError(null);
      return true;
    },
    []
  );

  const refresh = useCallback(async () => {
    if (!mountedRef.current) return;
    const refreshId = ++refreshSeqRef.current;
    const seq = ++requestSeqRef.current;
    const versionAtRequest = eventVersionRef.current;
    setLoading(true);
    setLoadError(null);
    try {
      const snapshot = await getAiTask();
      applySnapshot(seq, versionAtRequest, snapshot);
    } catch (error) {
      if (!mountedRef.current) return;
      if (refreshId !== refreshSeqRef.current) return;
      if (eventVersionRef.current !== versionAtRequest) return;
      if (seq < lastAppliedRequestRef.current) return;
      setLoadError(errorMessage(error));
    } finally {
      if (mountedRef.current && refreshId === refreshSeqRef.current) setLoading(false);
    }
  }, [applySnapshot]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    const handleEvent = (event: { payload: AiTaskSnapshot }) => {
      if (disposed) return;
      const payload = event.payload;
      if (payload.revision < currentRevisionRef.current) return;
      currentRevisionRef.current = payload.revision;
      eventVersionRef.current += 1;
      setLoadError(null);
      setTask(payload);
    };

    void (async () => {
      if (mountedRef.current) setSubscribeError(null);
      try {
        unlisten = await listen<AiTaskSnapshot>(AI_TASK_UPDATED_EVENT, handleEvent);
      } catch (error) {
        if (!disposed) setSubscribeError(errorMessage(error));
      }
      if (disposed) {
        unlisten?.();
        return;
      }
      await refresh();
    })();

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [refresh, retryToken]);

  const retry = useCallback(() => {
    setRetryToken((token) => token + 1);
  }, []);

  const start = useCallback(
    async (force: boolean) => {
      if (mountedRef.current) setActionError(null);
      const seq = ++requestSeqRef.current;
      const versionAtRequest = eventVersionRef.current;
      try {
        const snapshot = await startAiOrganization(force);
        applySnapshot(seq, versionAtRequest, snapshot);
      } catch (error) {
        if (!mountedRef.current) return;
        if (eventVersionRef.current !== versionAtRequest) return;
        if (seq !== requestSeqRef.current) return;
        if (seq < lastAppliedRequestRef.current) return;
        setActionError(errorMessage(error));
      }
    },
    [applySnapshot]
  );

  const cancel = useCallback(async () => {
    if (mountedRef.current) setActionError(null);
    const seq = ++requestSeqRef.current;
    const versionAtRequest = eventVersionRef.current;
    try {
      const snapshot = await cancelAiTask();
      applySnapshot(seq, versionAtRequest, snapshot);
    } catch (error) {
      if (!mountedRef.current) return;
      if (eventVersionRef.current !== versionAtRequest) return;
      if (seq !== requestSeqRef.current) return;
      if (seq < lastAppliedRequestRef.current) return;
      setActionError(errorMessage(error));
    }
  }, [applySnapshot]);

  return (
    <AiTaskContext.Provider
      value={{
        task,
        loading,
        loadError,
        subscribeError,
        actionError,
        refresh,
        retry,
        start,
        cancel,
      }}
    >
      {children}
    </AiTaskContext.Provider>
  );
}

export function useAiTask(): AiTaskContextValue {
  const value = useContext(AiTaskContext);
  if (!value) throw new Error("useAiTask must be used within an AiTaskProvider");
  return value;
}
