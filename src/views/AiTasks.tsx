import { useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { AlertCircle, CheckCircle2, ListTodo, Loader2, Square } from "lucide-react";
import { useAiTask } from "../context/AiTaskContext";
import type { AiTaskStatus } from "../lib/tauri";
import { cn } from "../utils";

const statusBadgeClass: Record<AiTaskStatus, string> = {
  idle: "text-muted",
  running: "border-accent-border bg-accent-bg text-accent",
  completed: "border-accent-border bg-accent-bg text-accent",
  failed: "border-danger/30 bg-danger-bg text-danger",
  cancelled: "text-muted",
};

function formatTime(ms: number): string {
  const date = new Date(ms);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleTimeString();
}

export function AiTasks() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { task, loading, loadError, subscribeError, actionError, retry, start, cancel } = useAiTask();
  const [pending, setPending] = useState(false);
  const [resumePending, setResumePending] = useState(false);
  const [resumeBaseline, setResumeBaseline] = useState<string | null>(null);
  const resumePendingRef = useRef(false);
  const canResume =
    task != null &&
    (task.status === "failed" || task.status === "cancelled") &&
    task.processedItems < task.totalItems;
  const taskKey = task
    ? `${task.revision}:${task.taskId ?? ""}:${task.status}:${task.finishedAt ?? ""}`
    : null;
  const resumePendingVisible =
    resumePending && canResume && !actionError && taskKey === resumeBaseline;

  useEffect(() => {
    if (!resumePending) return;
    if (!actionError && taskKey === resumeBaseline) return;
    resumePendingRef.current = false;
    setResumePending(false);
    setResumeBaseline(null);
  }, [actionError, resumeBaseline, resumePending, taskKey]);

  const errorLines: string[] = [];
  if (loadError) errorLines.push(t("aiTasks.loadFailed", { message: loadError }));
  if (subscribeError) errorLines.push(t("aiTasks.subscribeFailed", { message: subscribeError }));

  const loadErrorAlert = errorLines.length > 0 && (
    <div
      role="alert"
      className="app-panel flex items-start gap-2 border-danger/30 bg-danger-bg p-3 text-[13px] leading-5 text-danger"
    >
      <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
      <div className="min-w-0 flex-1 space-y-1">
        {errorLines.map((line) => (
          <p key={line} className="break-words">
            {line}
          </p>
        ))}
        <button type="button" onClick={retry} className="app-button-secondary mt-1">
          {t("aiTasks.retry")}
        </button>
      </div>
    </div>
  );

  if (!task) {
    return (
      <div className="app-page app-page-narrow">
        <div className="app-page-header">
          <h1 className="app-page-title">{t("aiTasks.title")}</h1>
          <p className="app-page-subtitle">{t("aiTasks.subtitle")}</p>
        </div>
        <div className="space-y-4">
          {loading ? (
            <div className="app-panel p-6 text-[13px] text-muted" role="status">
              {t("ai.loading")}
            </div>
          ) : errorLines.length > 0 ? (
            loadErrorAlert
          ) : (
            <div
              className="app-panel flex flex-wrap items-center justify-between gap-3 p-4 text-[13px] leading-5 text-muted"
              role="status"
            >
              <span>{t("aiTasks.noSnapshot")}</span>
              <button type="button" onClick={retry} className="app-button-secondary">
                {t("aiTasks.retry")}
              </button>
            </div>
          )}
        </div>
      </div>
    );
  }

  const running = task.status === "running";
  const percent = Math.min(100, Math.max(0, task.percent));
  const showStats =
    running || ((task.status === "failed" || task.status === "cancelled") && task.totalItems > 0);
  const StatusIcon =
    task.status === "completed"
      ? CheckCircle2
      : task.status === "failed"
        ? AlertCircle
        : running
          ? Loader2
          : ListTodo;
  const hint =
    task.status === "completed"
      ? t("aiTasks.completedHint")
      : task.status === "failed"
        ? t("aiTasks.failedHint")
        : task.status === "cancelled"
          ? t("aiTasks.cancelledHint")
          : t("aiTasks.idleHint");

  async function handleStop() {
    if (pending) return;
    setPending(true);
    try {
      await cancel();
    } finally {
      setPending(false);
    }
  }

  function handleResume() {
    if (!canResume || resumePendingRef.current) return;
    resumePendingRef.current = true;
    setResumeBaseline(taskKey);
    setResumePending(true);
    void start(false);
  }

  return (
    <div className="app-page app-page-narrow">
      <div className="app-page-header">
        <h1 className="app-page-title flex items-center gap-2">
          <ListTodo className="h-4 w-4 text-accent" />
          {t("aiTasks.title")}
        </h1>
        <p className="app-page-subtitle">{t("aiTasks.subtitle")}</p>
      </div>

      <div className="space-y-4">
        {loadErrorAlert}
        {actionError && (
          <div
            role="alert"
            className="app-panel flex items-start gap-2 border-danger/30 bg-danger-bg p-3 text-[13px] leading-5 text-danger"
          >
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
            <span>{actionError}</span>
          </div>
        )}

        <section className="app-panel p-5">
          <div className="flex items-start justify-between gap-4">
            <div className="space-y-2">
              <span className={cn("app-badge", statusBadgeClass[task.status])}>
                <StatusIcon className={cn("h-3.5 w-3.5", running && "animate-spin")} />
                {t(`aiTasks.status.${task.status}`)}
              </span>
              {running && task.cancelRequested && (
                <p className="text-[13px] leading-5 text-muted">{t("aiTasks.cancelling")}</p>
              )}
            </div>
            <span className="text-[17px] font-semibold leading-6 tabular-nums text-primary">
              {percent}%
            </span>
          </div>

          <div
            role="progressbar"
            aria-label={t("aiTasks.progressLabel")}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={percent}
            className="mt-4 h-1.5 overflow-hidden rounded-full bg-surface-hover"
          >
            <div
              className="h-full rounded-full bg-accent transition-[width]"
              style={{ width: `${percent}%` }}
            />
          </div>

          {showStats && (
            <div className="mt-4 space-y-1.5 text-[13px] leading-5 text-tertiary">
              <p>{t("aiTasks.processed", { processed: task.processedItems, total: task.totalItems })}</p>
              <p>{t("aiTasks.batches", { done: task.completedBatches, total: task.totalBatches })}</p>
              <p>{t("aiTasks.analyzed", { analyzed: task.analyzedSkills, total: task.totalSkills })}</p>
            </div>
          )}

          {(task.startedAt != null || task.finishedAt != null) && (
            <div className="mt-3 flex flex-wrap gap-x-5 gap-y-1 text-[12px] leading-5 text-muted">
              {task.startedAt != null && (
                <span>
                  {t("aiTasks.startedAt")} {formatTime(task.startedAt)}
                </span>
              )}
              {task.finishedAt != null && (
                <span>
                  {t("aiTasks.finishedAt")} {formatTime(task.finishedAt)}
                </span>
              )}
            </div>
          )}

          {task.status === "failed" && task.error && (
            <div
              role="alert"
              className="mt-4 rounded-lg border border-danger/30 bg-danger-bg px-3 py-2 text-[12px] leading-5 text-danger"
            >
              {task.error}
            </div>
          )}

          <p className="mt-4 text-[13px] leading-5 text-tertiary">{hint}</p>

          <div className="mt-5 flex flex-wrap items-center gap-2">
            {running ? (
              <button
                type="button"
                onClick={() => void handleStop()}
                disabled={task.cancelRequested || pending}
                className="app-button-secondary border-danger/30 text-danger hover:bg-danger-bg"
              >
                <Square className="h-3.5 w-3.5" />
                {t("aiTasks.stop")}
              </button>
            ) : (
              <>
                {canResume && (
                  <button
                    type="button"
                    onClick={handleResume}
                    disabled={resumePendingVisible || loading}
                    className="app-button-primary"
                  >
                    {resumePendingVisible && <Loader2 className="h-4 w-4 animate-spin" />}
                    {resumePendingVisible
                      ? t("ai.analyzing")
                      : task.status === "failed"
                        ? t("aiTasks.retryIncomplete")
                        : t("aiTasks.continueIncomplete")}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => navigate("/my-skills?group=ai")}
                  className="app-button-secondary"
                >
                  {t("aiTasks.goToAi")}
                </button>
              </>
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
