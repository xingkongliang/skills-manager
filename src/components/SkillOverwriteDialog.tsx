import { useCallback, useEffect, useId, useRef, useState } from "react";
import { AlertTriangle, Loader2, X } from "lucide-react";
import { useTranslation } from "react-i18next";

export interface SkillOverwriteDialogProps {
  open: boolean;
  skillNames: string[];
  onCancel: () => void;
  onKeepExisting: () => Promise<void>;
  onOverwrite: () => Promise<void>;
}

type RunningAction = "keep" | "overwrite" | null;

const NAME_SENTINEL = "\u0000SKILL_NAME\u0000";

const FOCUSABLE_SELECTOR = [
  'button:not([disabled])',
  '[href]',
  'input:not([disabled])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[tabindex]:not([tabindex="-1"])',
].join(", ");

export function SkillOverwriteDialog({
  open,
  skillNames,
  onCancel,
  onKeepExisting,
  onOverwrite,
}: SkillOverwriteDialogProps) {
  const { t } = useTranslation();
  const titleId = useId();
  const descId = useId();
  const [runningAction, setRunningAction] = useState<RunningAction>(null);
  const runningRef = useRef(false);
  const panelRef = useRef<HTMLDivElement | null>(null);
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const keepBtnRef = useRef<HTMLButtonElement | null>(null);
  const overwriteBtnRef = useRef<HTMLButtonElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const lastActionRef = useRef<Exclude<RunningAction, null> | null>(null);

  const isVisible = open && skillNames.length > 0;
  const busy = runningAction !== null;
  const isMultiple = skillNames.length >= 2;
  const singleName = skillNames[0] ?? "";

  const handleClose = useCallback(() => {
    if (runningRef.current) return;
    onCancel();
  }, [onCancel]);

  const runAction = useCallback(
    async (action: Exclude<RunningAction, null>, handler: () => Promise<void>) => {
      if (runningRef.current) return;
      runningRef.current = true;
      lastActionRef.current = action;
      setRunningAction(action);
      try {
        await handler();
      } catch {
        // The caller surfaces the error; unlock the dialog so the user can retry or cancel.
      } finally {
        runningRef.current = false;
        setRunningAction(null);
      }
    },
    [],
  );

  // Remember the trigger element on open, place initial focus on Cancel, and
  // restore focus to the trigger when the dialog closes.
  useEffect(() => {
    if (!isVisible) return;
    previousFocusRef.current =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    lastActionRef.current = null;
    cancelBtnRef.current?.focus();

    return () => {
      lastActionRef.current = null;
      const target = previousFocusRef.current;
      previousFocusRef.current = null;
      if (target && target.isConnected) {
        target.focus();
      }
    };
  }, [isVisible]);

  // Keep focus inside the dialog container while buttons are disabled during an
  // active action, and restore focus to the triggering action button if the
  // dialog unlocks after a failure.
  useEffect(() => {
    if (!isVisible) return;
    if (runningAction !== null) {
      panelRef.current?.focus();
      return;
    }
    const actionToRestore = lastActionRef.current;
    if (actionToRestore === null) return;
    lastActionRef.current = null;
    if (actionToRestore === "keep") {
      keepBtnRef.current?.focus();
    } else {
      overwriteBtnRef.current?.focus();
    }
  }, [isVisible, runningAction]);

  // Escape cancels when idle; Tab / Shift+Tab stays trapped inside the panel.
  useEffect(() => {
    if (!isVisible) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (!runningRef.current) {
          event.preventDefault();
          handleClose();
        }
        return;
      }
      if (event.key !== "Tab") return;
      const panel = panelRef.current;
      if (!panel) return;
      const focusables = Array.from(
        panel.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR),
      ).filter((el) => el.offsetParent !== null || el === document.activeElement);
      if (focusables.length === 0) {
        event.preventDefault();
        if (document.activeElement !== panel) {
          panel.focus();
        }
        return;
      }
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      const active = document.activeElement;
      if (event.shiftKey) {
        if (active === first || active === panel || !panel.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last || active === panel || !panel.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isVisible, handleClose]);

  if (!isVisible) return null;

  const renderSingleBody = () => {
    const template = t("install.overwriteDialog.singleMessage", {
      name: NAME_SENTINEL,
    });
    const parts = template.split(NAME_SENTINEL);
    if (parts.length !== 2) {
      return t("install.overwriteDialog.singleMessage", { name: singleName });
    }
    return (
      <>
        {parts[0]}
        <span className="font-medium text-secondary break-all">{singleName}</span>
        {parts[1]}
      </>
    );
  };

  const keepIdleLabel = t("install.overwriteDialog.keepExisting");
  const keepLoadingLabel = t("install.overwriteDialog.installing");
  const overwriteIdleLabel = isMultiple
    ? t("install.overwriteDialog.overwriteAll")
    : t("install.overwriteDialog.overwrite");
  const overwriteLoadingLabel = t("install.overwriteDialog.overwriting");
  const liveStatusMessage =
    runningAction === "overwrite"
      ? overwriteLoadingLabel
      : runningAction === "keep"
        ? keepLoadingLabel
        : "";

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center px-4">
      <div
        className="absolute inset-0 bg-black/70 backdrop-blur-sm"
        onClick={handleClose}
      />
      <div
        ref={panelRef}
        tabIndex={-1}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={descId}
        className="relative flex w-full max-w-[440px] max-h-[calc(85vh/var(--app-scale,1))] flex-col rounded-xl border border-border bg-surface p-5 shadow-2xl outline-none focus-visible:ring-2 focus-visible:ring-accent"
      >
        <span
          role="status"
          aria-live="polite"
          aria-atomic="true"
          className="sr-only"
        >
          {liveStatusMessage}
        </span>

        {/* Header */}
        <div className="mb-4 flex shrink-0 items-center justify-between gap-2">
          <h2
            id={titleId}
            className="flex min-w-0 items-center gap-2 text-[13px] font-semibold text-primary"
          >
            <AlertTriangle
              className="h-4 w-4 shrink-0 text-amber-600 dark:text-amber-400"
              aria-hidden="true"
            />
            <span className="truncate">{t("install.overwriteDialog.title")}</span>
          </h2>
          <button
            type="button"
            onClick={handleClose}
            disabled={busy}
            aria-label={t("common.close")}
            className="shrink-0 rounded-md p-1 text-muted transition-colors outline-none hover:text-secondary focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-surface disabled:cursor-not-allowed disabled:opacity-50"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        {/* Body */}
        <p id={descId} className="shrink-0 text-[13px] text-tertiary">
          {isMultiple
            ? t("install.overwriteDialog.multipleMessage", {
                count: skillNames.length,
              })
            : renderSingleBody()}
        </p>

        {/* Conflict list (2+ items) */}
        {isMultiple ? (
          <div
            className="mt-3 max-h-[224px] min-h-0 overflow-x-hidden overflow-y-auto rounded-lg border border-border-subtle bg-bg-secondary p-2 dark:[color-scheme:dark]"
            style={{ scrollbarGutter: "stable" }}
          >
            <ul className="flex flex-col gap-1">
              {skillNames.map((name) => (
                <li
                  key={name}
                  className="flex min-h-[28px] min-w-0 items-center px-2 py-1.5"
                >
                  <span
                    className="min-w-0 truncate text-[12px] leading-4 font-medium text-secondary"
                    title={name}
                  >
                    {name}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        ) : null}

        {/* Footer actions */}
        <div
          aria-busy={busy || undefined}
          className="mt-5 flex shrink-0 justify-end gap-2"
        >
          <button
            ref={cancelBtnRef}
            type="button"
            onClick={handleClose}
            disabled={busy}
            className="shrink-0 whitespace-nowrap rounded-lg px-3 py-1.5 text-[13px] font-medium text-tertiary transition-colors outline-none hover:bg-surface-hover hover:text-secondary focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-surface disabled:cursor-not-allowed disabled:opacity-50"
          >
            {t("common.cancel")}
          </button>

          <button
            ref={keepBtnRef}
            type="button"
            onClick={() => void runAction("keep", onKeepExisting)}
            disabled={busy}
            className="inline-grid shrink-0 place-items-center whitespace-nowrap rounded-lg border border-border bg-surface px-3 py-1.5 text-[13px] font-medium text-secondary transition-colors outline-none hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-surface disabled:cursor-not-allowed disabled:opacity-50"
          >
            <span
              className="col-start-1 row-start-1 inline-flex items-center justify-center gap-1.5"
              aria-hidden={runningAction === "keep" ? "true" : undefined}
              style={{ visibility: runningAction === "keep" ? "hidden" : "visible" }}
            >
              {keepIdleLabel}
            </span>
            <span
              className="col-start-1 row-start-1 inline-flex items-center justify-center gap-1.5"
              aria-hidden={runningAction !== "keep" ? "true" : undefined}
              style={{ visibility: runningAction === "keep" ? "visible" : "hidden" }}
            >
              <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" aria-hidden="true" />
              {keepLoadingLabel}
            </span>
          </button>

          <button
            ref={overwriteBtnRef}
            type="button"
            onClick={() => void runAction("overwrite", onOverwrite)}
            disabled={busy}
            className="inline-grid shrink-0 place-items-center whitespace-nowrap rounded-lg border border-danger bg-danger px-3 py-1.5 text-[13px] font-medium text-white transition-colors outline-none hover:border-red-700 hover:bg-red-700 focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-offset-2 focus-visible:ring-offset-surface disabled:cursor-not-allowed disabled:opacity-50 dark:text-background dark:hover:border-red-400 dark:hover:bg-red-400"
          >
            <span
              className="col-start-1 row-start-1 inline-flex items-center justify-center gap-1.5"
              aria-hidden={runningAction === "overwrite" ? "true" : undefined}
              style={{ visibility: runningAction === "overwrite" ? "hidden" : "visible" }}
            >
              {overwriteIdleLabel}
            </span>
            <span
              className="col-start-1 row-start-1 inline-flex items-center justify-center gap-1.5"
              aria-hidden={runningAction !== "overwrite" ? "true" : undefined}
              style={{ visibility: runningAction === "overwrite" ? "visible" : "hidden" }}
            >
              <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" aria-hidden="true" />
              {overwriteLoadingLabel}
            </span>
          </button>
        </div>
      </div>
    </div>
  );
}
