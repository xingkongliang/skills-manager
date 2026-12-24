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
  actionError: string | null;
  refresh: () => Promise<void>;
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
  const [actionError, setActionError] = useState<string | null>(null);
  // Bumped by every pushed event. A response is only written when no event
  // arrived after the request was issued, so a late response cannot roll the
  // task back to an older snapshot.
  const eventVersionRef = useRef(0);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refresh = useCallback(async () => {
    if (!mountedRef.current) return;
    const versionAtRequest = eventVersionRef.current;
    setLoading(true);
    try {
      const snapshot = await getAiTask();
      if (!mountedRef.current) return;
      if (eventVersionRef.current === versionAtRequest) setTask(snapshot);
    } catch {
      // A read failure keeps the last known snapshot; start/cancel failures are
      // surfaced through actionError.
    } finally {
      if (mountedRef.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    const handleEvent = (event: { payload: AiTaskSnapshot }) => {
      if (disposed) return;
      eventVersionRef.current += 1;
      setTask(event.payload);
    };

    void (async () => {
      try {
        unlisten = await listen<AiTaskSnapshot>(AI_TASK_UPDATED_EVENT, handleEvent);
      } catch {
        // Without the event bridge the initial read still gives us a snapshot.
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
  }, [refresh]);

  const start = useCallback(async (force: boolean) => {
    if (mountedRef.current) setActionError(null);
    const versionAtRequest = eventVersionRef.current;
    try {
      const snapshot = await startAiOrganization(force);
      if (!mountedRef.current) return;
      if (eventVersionRef.current === versionAtRequest) setTask(snapshot);
    } catch (error) {
      if (!mountedRef.current) return;
      setActionError(errorMessage(error));
    }
  }, []);

  const cancel = useCallback(async () => {
    if (mountedRef.current) setActionError(null);
    const versionAtRequest = eventVersionRef.current;
    try {
      const snapshot = await cancelAiTask();
      if (!mountedRef.current) return;
      if (eventVersionRef.current === versionAtRequest) setTask(snapshot);
    } catch (error) {
      if (!mountedRef.current) return;
      setActionError(errorMessage(error));
    }
  }, []);

  return (
    <AiTaskContext.Provider value={{ task, loading, actionError, refresh, start, cancel }}>
      {children}
    </AiTaskContext.Provider>
  );
}

export function useAiTask(): AiTaskContextValue {
  const value = useContext(AiTaskContext);
  if (!value) throw new Error("useAiTask must be used within an AiTaskProvider");
  return value;
}
