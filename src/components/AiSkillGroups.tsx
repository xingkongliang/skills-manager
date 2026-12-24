import { useEffect, useId, useRef, useState } from "react";
import { Loader2, Sparkles } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { useAiTask } from "../context/AiTaskContext";
import { getErrorMessage } from "../lib/error";
import { groupSkillsByAi, UNCLASSIFIED_KEY, usableScore } from "../lib/aiOrganization";
import * as api from "../lib/tauri";
import type { AiOrganizationView, ManagedSkill } from "../lib/tauri";

const alertClass =
  "rounded-lg border border-border-subtle bg-red-500/10 px-3 py-2 text-[12px] text-red-600 dark:text-red-400";

function formatAnalyzedAt(value: unknown): { label: string; iso: string } | null {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return null;
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return null;
  return { label: date.toLocaleString(), iso: date.toISOString() };
}

type AnalyzeMode = "start" | "continue" | "reanalyze";

function analyzeModeFor(view: AiOrganizationView): AnalyzeMode | null {
  if (!view.enabled || view.totalSkills <= 0) return null;
  if (view.analyzedSkills <= 0) return "start";
  if (view.analyzedSkills < view.totalSkills) return "continue";
  return "reanalyze";
}

export function AiSkillGroups({
  skills,
  onOpenSkill,
}: {
  skills: ManagedSkill[];
  onOpenSkill: (id: string) => void;
}) {
  const { t } = useTranslation();
  const [view, setView] = useState<AiOrganizationView | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadFailed, setLoadFailed] = useState(false);
  const [loadDetail, setLoadDetail] = useState("");
  const [reloadKey, setReloadKey] = useState(0);
  const [startPending, setStartPending] = useState(false);
  const [startBaseline, setStartBaseline] = useState<string | null>(null);
  const { task, start, actionError } = useAiTask();
  const running = task?.status === "running";
  const baseId = useId();
  const loadSeq = useRef(0);
  const mountedRef = useRef(false);
  const startPendingRef = useRef(false);
  const previousTaskRef = useRef(task);
  const terminalKey =
    task && task.status !== "running" && task.finishedAt != null
      ? `${task.taskId ?? ""}:${task.finishedAt}`
      : null;
  const handledTerminalRef = useRef<string | null>(terminalKey);
  // Keep the button pending from the click until the task state or an action
  // error is actually observed, so an early-resolving start() cannot re-enable it.
  const startPendingVisible =
    startPending && !running && !actionError && terminalKey === startBaseline;
  const analyzing = running || startPendingVisible;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    const seq = ++loadSeq.current;
    api.getAiOrganization().then(
      (result) => {
        if (cancelled || !mountedRef.current || seq !== loadSeq.current) return;
        setView(result);
        setLoadFailed(false);
        setLoadDetail("");
        setLoading(false);
      },
      (error: unknown) => {
        if (cancelled || !mountedRef.current || seq !== loadSeq.current) return;
        setLoadFailed(true);
        setLoadDetail(getErrorMessage(error, ""));
        setLoading(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [reloadKey]);

  function retryLoad() {
    if (loading || !mountedRef.current) return;
    setLoading(true);
    setLoadFailed(false);
    setLoadDetail("");
    setReloadKey((key) => key + 1);
  }

  useEffect(() => {
    const previousTask = previousTaskRef.current;
    previousTaskRef.current = task;
    if (!terminalKey || handledTerminalRef.current === terminalKey) return;
    handledTerminalRef.current = terminalKey;
    // The first snapshot after mount is initial hydration, not a transition.
    if (!previousTask) return;
    // A task reaching a terminal state is an external signal to re-read the
    // analysis file; this runs once per terminal snapshot.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setReloadKey((k) => k + 1);
  }, [task, terminalKey]);

  useEffect(() => {
    if (!startPending) return;
    if (!running && !actionError && terminalKey === startBaseline) return;
    startPendingRef.current = false;
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setStartBaseline(null);
    setStartPending(false);
  }, [actionError, running, startBaseline, startPending, terminalKey]);

  if (loading && !view) {
    return (
      <div
        role="status"
        className="flex flex-col items-center justify-center gap-2 py-16 text-[13px] text-muted"
      >
        <Loader2 className="h-5 w-5 animate-spin" />
        <span>{t("ai.loading")}</span>
      </div>
    );
  }

  if (!view) {
    const loadFailedLabel = t("ai.loadFailed");
    return (
      <div className="flex flex-col gap-3 pb-8">
        {loadFailed && (
          <div role="alert" className={`${alertClass} flex flex-wrap items-center justify-between gap-2`}>
            <span>
              {loadFailedLabel}
              {loadDetail && loadDetail !== loadFailedLabel ? `：${loadDetail}` : ""}
            </span>
            <button
              type="button"
              onClick={retryLoad}
              disabled={loading}
              className="app-button-secondary px-3 py-1.5"
            >
              {t("ai.retry")}
            </button>
          </div>
        )}
      </div>
    );
  }

  const groups = groupSkillsByAi(skills, view.file);
  const analyses = view.file?.skills ?? {};
  const mode = analyzeModeFor(view);
  const analyzeLabel =
    mode === "start" ? t("ai.start") : mode === "continue" ? t("ai.continue") : t("ai.reanalyze");
  const errorText = actionError ?? (task?.status === "failed" ? task.error : null);
  function handleAnalyze(force: boolean) {
    if (!view || running || !mode || startPendingRef.current) return;
    startPendingRef.current = true;
    setStartBaseline(terminalKey);
    setStartPending(true);
    void start(force);
  }

  return (
    <div className="flex flex-col gap-4 pb-8">
      <div className="app-panel flex flex-wrap items-center justify-between gap-3 px-4 py-3">
        <div className="flex flex-1 flex-wrap items-center gap-x-4 gap-y-1 text-[12px] text-muted">
          <span className="inline-flex items-center gap-1.5 text-[13px] font-medium text-secondary">
            <Sparkles className="h-4 w-4 text-accent" />
            {t("ai.total", { count: view.totalSkills })}
          </span>
          <span>{t("ai.analyzed", { count: view.analyzedSkills })}</span>
          <span>{t("ai.tokens", { count: view.estimatedTokens })}</span>
          <span>{t("ai.batches", { count: view.estimatedBatches })}</span>
        </div>
        {mode && (
          <button
            type="button"
            onClick={() => handleAnalyze(mode === "reanalyze")}
            disabled={analyzing}
            className="app-button-primary"
          >
            {analyzing ? (
              <Loader2 className="h-4 w-4 animate-spin" />
            ) : (
              <Sparkles className="h-4 w-4" />
            )}
            {analyzing ? t("ai.analyzing") : analyzeLabel}
          </button>
        )}
      </div>

      {running && task && (
        <div className="flex flex-wrap items-center gap-2 text-[12px] text-muted">
          <span>{t("ai.taskRunningHint", { percent: task.percent })}</span>
          <Link
            to="/tasks"
            className="inline-flex items-center gap-1 font-medium text-accent hover:underline"
          >
            {t("ai.openTask")}
          </Link>
        </div>
      )}

      {!view.enabled && (
        <div className="app-panel px-4 py-3 text-[13px] text-muted">{t("ai.disabledHint")}</div>
      )}

      {view.enabled && view.totalSkills === 0 && (
        <div className="app-panel px-4 py-3 text-[13px] text-muted">{t("ai.empty")}</div>
      )}

      {errorText && (
        <div role="alert" className={alertClass}>
          {errorText}
        </div>
      )}

      {groups.map((group, groupIndex) => {
        const label = group.key === UNCLASSIFIED_KEY ? t("ai.unclassified") : group.label;
        return (
          <section key={group.key} aria-label={label} className="flex flex-col gap-2">
            <div className="flex items-center gap-2">
              <h2 className="text-[14px] font-semibold text-secondary">{label}</h2>
              <span className="app-badge">{group.skills.length}</span>
              <span className="text-[12px] text-muted">
                {group.averageScore !== null
                  ? t("ai.score", { score: group.averageScore })
                  : t("ai.unscored")}
              </span>
            </div>
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
              {group.skills.map((skill, skillIndex) => {
                const analysis = analyses[skill.id];
                const analyzedAt = analysis ? formatAnalyzedAt(analysis.analyzedAt) : null;
                const nameId = `${baseId}-skill-${groupIndex}-${skillIndex}`;
                return (
                  <article
                    key={skill.id}
                    className="app-panel relative flex h-full flex-col gap-2 p-4 transition-colors hover:bg-surface-hover"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <h3
                        id={nameId}
                        className="truncate text-[14px] font-semibold text-secondary"
                      >
                        {skill.name}
                      </h3>
                      {analysis && (
                        <span className="shrink-0 text-[12px] font-medium text-accent-light">
                          {usableScore(analysis) !== null
                            ? t("ai.score", { score: analysis.score })
                            : t("ai.unscored")}
                        </span>
                      )}
                    </div>
                    {analysis ? (
                      <>
                        <p className="text-[13px] leading-5 text-secondary">{analysis.summary}</p>
                        <p className="text-[12px] leading-5 text-muted">{analysis.reason}</p>
                        {analyzedAt && (
                          <time className="text-[11px] text-faint" dateTime={analyzedAt.iso}>
                            {analyzedAt.label}
                          </time>
                        )}
                      </>
                    ) : (
                      <p className="text-[12px] text-muted">{t("ai.pending")}</p>
                    )}
                    <button
                      type="button"
                      onClick={() => onOpenSkill(skill.id)}
                      aria-labelledby={nameId}
                      className="absolute inset-0 rounded-xl outline-none focus-visible:ring-2 focus-visible:ring-accent"
                    />
                  </article>
                );
              })}
            </div>
          </section>
        );
      })}
    </div>
  );
}
