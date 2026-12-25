import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { getErrorMessage, isAppError } from "../lib/error";
import type { Preset } from "../lib/tauri";
import { compactHomePath } from "../utils";

/**
 * Adding a preset to agents: says how it went, and when something is in the way
 * names it and offers to retry. `write` adds what the agents lack as one batch.
 * It resolves to why each item that could not be written failed, and rejects if
 * nothing was written. Render `dialog`; it goes away when the page goes on to
 * another `scope`.
 */
export function usePresetAdd(onComplete: () => Promise<void>, scope: string) {
  const { t } = useTranslation();
  const [addingId, setAddingId] = useState<string | null>(null);
  const [blocked, setBlocked] = useState<{
    preset: Preset;
    paths: string[];
    retry: () => Promise<void>;
  } | null>(null);

  // What the page shows now; null once it is gone.
  const shown = useRef<string | null>(null);
  useEffect(() => {
    shown.current = scope;
    return () => {
      shown.current = null;
      setBlocked(null);
    };
  }, [scope]);

  const add = useCallback((preset: Preset, write: () => Promise<string[]>) => {
    const askedOn = shown.current;
    // A retry runs the same `write`: the page may show other agents by then.
    const run = async () => {
      setAddingId(preset.id);
      try {
        const failures = await write();
        if (failures.length === 0) toast.success(t("presetActions.addedToast", { name: preset.name }));
        else toast.error(`${t("presetActions.partialFailedToast", { count: failures.length })} — ${failures[0]}`);
      } catch (error) {
        const paths = (isAppError(error) && error.details?.conflicts.map(({ path }) => path)) || [];
        if (paths.length > 0) {
          // Nothing was written, so there is nothing to refresh. A refresh
          // could take away the part of the page that shows `dialog`.
          setAddingId(null);
          if (shown.current === askedOn) setBlocked({ preset, paths, retry: run });
          else toast.error(`${t("presetActions.blockedTitle", { name: preset.name })} — ${compactHomePath(paths[0])}`);
          return;
        }
        toast.error(getErrorMessage(error, t("common.error")));
      }
      try {
        await onComplete();
      } catch (error) {
        toast.error(getErrorMessage(error, t("common.error")));
      } finally {
        setAddingId(null);
      }
    };
    return run();
  }, [onComplete, t]);

  const dialog = blocked && (
    <ConfirmDialog
      open
      title={t("presetActions.blockedTitle", { name: blocked.preset.name })}
      message={t("presetActions.blockedMessage")}
      details={blocked.paths.map(compactHomePath)}
      tone="warning"
      confirmLabel={t("common.retry")}
      // Closes at once; a retry that is blocked again opens a new one, which
      // must stay.
      onClose={() => setBlocked((current) => (current === blocked ? null : current))}
      onConfirm={async () => void blocked.retry()}
    />
  );

  return { add, addingId, dialog };
}
