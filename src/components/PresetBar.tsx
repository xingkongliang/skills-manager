import { useCallback, useMemo, useState } from "react";
import { Check, Loader2, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { cn, compactHomePath } from "../utils";
import { computePresetStatus, type PresetStatusMode } from "../lib/presetStatus";
import { getPresetIconOption } from "../lib/presetIcons";
import type { ManagedSkill, Preset } from "../lib/tauri";
import { getErrorMessage, isAppError } from "../lib/error";
import { ConfirmDialog } from "./ConfirmDialog";

export interface PresetBarProps {
  presets: Preset[];
  managedSkills: ManagedSkill[];
  agentKeys: string[];
  existsInWorkspace: (skill: ManagedSkill, agentKey: string) => boolean;
  /** Add what the agents lack of a preset, as one batch. Resolves to why each
   *  item that could not be written failed; rejects if nothing was written. */
  onAddPreset: (preset: Preset) => Promise<string[]>;
  onRemoveSkill: (skill: ManagedSkill, agentKey: string) => Promise<void>;
  onComplete: () => Promise<void>;
  /** Names of other agents reading the same folders: they get and lose the
   *  skills too. */
  alsoAffects?: string[];
  /** Asked after the bar's own question; resolving false cancels. */
  confirmRemove?: (pairs: SkillAgentPair[]) => Promise<boolean>;
  /** Whether the status badge counts agent copies or logical skills. */
  statusMode?: PresetStatusMode;
}

type SkillAgentPair = { skill: ManagedSkill; agentKey: string };

/** What the bar asks or tells before it goes on. */
type Question =
  | { kind: "shared"; preset: Preset }
  // The pairs as asked about: a refresh must not add to what is removed.
  | { kind: "remove"; preset: Preset; pairs: SkillAgentPair[] }
  | { kind: "blocked"; preset: Preset; paths: string[]; retry: () => Promise<void> };

export function PresetBar({
  presets,
  managedSkills,
  agentKeys,
  existsInWorkspace,
  onAddPreset,
  onRemoveSkill,
  onComplete,
  alsoAffects = [],
  confirmRemove,
  statusMode = "agent-pair",
}: PresetBarProps) {
  const { t } = useTranslation();
  const [loadingKey, setLoadingKey] = useState<string | null>(null);
  const [question, setQuestion] = useState<Question | null>(null);

  const statuses = useMemo(() => {
    const map = new Map<string, ReturnType<typeof computePresetStatus>>();
    for (const preset of presets) {
      map.set(
        preset.id,
        computePresetStatus(preset, managedSkills, agentKeys, existsInWorkspace, statusMode)
      );
    }
    return map;
  }, [presets, managedSkills, agentKeys, existsInWorkspace, statusMode]);

  const visiblePresets = useMemo(
    () => presets.filter((p) => statuses.get(p.id)?.status !== "empty"),
    [presets, statuses]
  );

  const pairsOf = useCallback((preset: Preset, installed: boolean) =>
    managedSkills
      .filter((s) => s.preset_ids.includes(preset.id))
      .flatMap((skill) =>
        agentKeys
          .filter((agentKey) => existsInWorkspace(skill, agentKey) === installed)
          .map((agentKey) => ({ skill, agentKey }))
      ),
  [agentKeys, existsInWorkspace, managedSkills]);

  const handleActivate = useCallback((preset: Preset) => {
    // Named so that a retry adds to the agents this was for: the workspace may
    // show others by the time it is blocked.
    const run = async () => {
      const missing = pairsOf(preset, false).length;
      setLoadingKey(`${preset.id}-add`);
      let blocked: string[] = [];
      try {
        const failures = await onAddPreset(preset);
        const added = missing - failures.length;
        if (added > 0) {
          toast.success(t("presetActions.addedToast", { added, skipped: pairsOf(preset, true).length }));
        }
        if (failures.length > 0) {
          toast.error(
            `${t("presetActions.partialFailedToast", { count: failures.length })} — ${failures[0]}`
          );
        }
      } catch (error) {
        blocked = (isAppError(error) && error.details?.conflicts.map(({ path }) => path)) || [];
        if (blocked.length === 0) toast.error(getErrorMessage(error, t("common.error")));
      }
      try {
        await onComplete();
      } catch (error) {
        toast.error(getErrorMessage(error, t("common.error")));
      } finally {
        setLoadingKey(null);
      }
      if (blocked.length > 0) setQuestion({ kind: "blocked", preset, paths: blocked, retry: run });
    };
    return run();
  }, [onAddPreset, onComplete, pairsOf, t]);

  const handleClick = (preset: Preset) => {
    if (pairsOf(preset, false).length === 0) toast.info(t("presetActions.nothingToAdd"));
    else if (alsoAffects.length > 0) setQuestion({ kind: "shared", preset });
    else void handleActivate(preset);
  };

  const handleDeactivate = useCallback(async (preset: Preset, pairs: SkillAgentPair[]) => {
    // Busy before asking, so a second click cannot start another removal.
    setLoadingKey(`${preset.id}-remove`);
    try {
      if (confirmRemove && !(await confirmRemove(pairs))) return;
      let removed = 0, failed = 0;
      const failures: string[] = [];
      for (const { skill, agentKey } of pairs) {
        try { await onRemoveSkill(skill, agentKey); removed++; }
        catch (e) { failed++; failures.push(getErrorMessage(e, t("common.error"))); }
      }
      if (removed > 0) {
        toast.success(t("presetActions.removedToast", { removed }));
      } else if (failed === 0) {
        toast.info(t("presetActions.nothingToRemove"));
      }
      if (failed > 0) {
        toast.error(
          [t("presetActions.partialFailedToast", { count: failed }), failures[0]]
            .filter(Boolean)
            .join(" — "),
        );
      }
      await onComplete();
    } catch (error) {
      toast.error(getErrorMessage(error, t("common.error")));
    } finally {
      setLoadingKey(null);
    }
  }, [confirmRemove, onComplete, onRemoveSkill, t]);

  if (visiblePresets.length === 0) return null;

  const busy = loadingKey !== null;
  const removing = question?.kind === "remove"
    ? [...new Map(question.pairs.map(({ skill }) => [skill.id, skill.name])).values()]
    : [];

  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1.5">
      <span className="shrink-0 text-[12px] text-muted">{t("sidebar.presets")}</span>
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
        {visiblePresets.map((preset) => {
          const s = statuses.get(preset.id)!;
          const presetIcon = getPresetIconOption(preset);
          const Icon = presetIcon.icon;
          const isLoading = loadingKey?.startsWith(preset.id) ?? false;

          return (
            <div key={preset.id} className="inline-flex shrink-0 items-center gap-0.5">
              <button
                type="button"
                onClick={() => {
                  if (!busy) handleClick(preset);
                }}
                disabled={busy}
                title={preset.description ? `${preset.name} — ${preset.description}` : preset.name}
                className={cn(
                  "inline-flex shrink-0 items-center gap-1 rounded-full border px-2.5 py-0.5 text-[12px] font-medium transition-colors disabled:opacity-50",
                  s.status === "active"
                    ? `${presetIcon.activeClass} ${presetIcon.colorClass}`
                    : s.status === "partial"
                    ? "border-amber-400/50 bg-amber-500/8 text-amber-600 dark:text-amber-400 hover:bg-amber-500/12"
                    : "border-border-subtle text-faint hover:border-border hover:text-muted"
                )}
              >
                {isLoading
                  ? <Loader2 className="h-3 w-3 animate-spin" />
                  : <Icon className="h-3 w-3" />}
                <span className="max-w-[140px] truncate">{preset.name}</span>
                {s.status === "active" && <Check className="h-3 w-3 shrink-0" />}
                {s.status === "partial" && (
                  <span className="rounded-full bg-amber-500/20 px-1.5 py-px text-[11px] font-semibold">
                    {s.installed}/{s.total}
                  </span>
                )}
              </button>
              {s.status !== "inactive" && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => { if (!busy) setQuestion({ kind: "remove", preset, pairs: pairsOf(preset, true) }); }}
                  title={t("presetActions.removePreset", { name: preset.name })}
                  aria-label={t("presetActions.removePreset", { name: preset.name })}
                  className="rounded-md p-1 text-muted transition-colors hover:bg-surface-hover hover:text-secondary disabled:opacity-50"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>
          );
        })}
      </div>
      {question && (
        <ConfirmDialog
          open
          title={t(`presetActions.${question.kind}Title`, { name: question.preset.name })}
          message={[
            t(`presetActions.${question.kind}Message`, {
              agents: alsoAffects.join(", "),
              count: removing.length,
            }),
            question.kind === "remove" && alsoAffects.length > 0 &&
              t("sharedFolder.message", { agents: alsoAffects.join(", ") }),
          ].filter(Boolean).join(" ")}
          details={question.kind === "blocked" ? question.paths.map(compactHomePath) : [...new Set(removing)]}
          tone={question.kind === "remove" ? "danger" : "warning"}
          confirmLabel={t(
            question.kind === "blocked"
              ? "common.retry"
              : question.kind === "remove"
              ? "presetActions.removeMatching"
              : "presetActions.addMissing"
          )}
          // The answer closes the dialog at once and the chip shows progress;
          // a retry that is blocked again asks a new question, which must stay.
          onClose={() => setQuestion((current) => (current === question ? null : current))}
          onConfirm={async () => {
            if (question.kind === "remove") void handleDeactivate(question.preset, question.pairs);
            else if (question.kind === "blocked") void question.retry();
            else void handleActivate(question.preset);
          }}
        />
      )}
    </div>
  );
}
