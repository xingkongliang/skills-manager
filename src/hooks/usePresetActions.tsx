import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { getErrorMessage } from "../lib/error";
import { computePresetStatus } from "../lib/presetStatus";
import type { ManagedSkill, Preset } from "../lib/tauri";
import { usePresetAdd } from "./usePresetAdd";

type SkillAgentPair = { skill: ManagedSkill; agentKey: string };

export interface PresetActionsOptions {
  /** What the page shows. Going on to something else drops an open question. */
  scope: string;
  presets: Preset[];
  managedSkills: ManagedSkill[];
  /** The agents a preset is added to and removed from. */
  agents: { key: string; display_name: string }[];
  existsInWorkspace: (skill: ManagedSkill, agentKey: string) => boolean;
  /** Add what the agents lack of a preset, as one batch (see `usePresetAdd`). */
  onAddPreset: (preset: Preset) => Promise<string[]>;
  onRemoveSkill: (skill: ManagedSkill, agentKey: string) => Promise<void>;
  onComplete: () => Promise<void>;
  /** Names of the other agents reading the folders of these: they get and lose
   *  the skills too. */
  alsoReadBy?: (agentKeys: string[]) => string[];
  /** Asked after the own question; resolving false cancels. */
  confirmRemove?: (pairs: SkillAgentPair[]) => Promise<boolean>;
}

/** Asked before going on. Everything is fixed when asking: neither a refresh
 *  nor another page may change what the answer does. */
interface Question {
  kind: "add" | "remove";
  preset: Preset;
  message: string;
  details?: string[];
  proceed: () => Promise<void>;
}

/**
 * Adding presets to the agents of a page and removing them. One per page, for
 * all its `PresetMenu`s. Render `dialogs` where no refresh can unmount it.
 */
export function usePresetActions({
  scope,
  presets,
  managedSkills,
  agents,
  existsInWorkspace,
  onAddPreset,
  onRemoveSkill,
  onComplete,
  alsoReadBy,
  confirmRemove,
}: PresetActionsOptions) {
  const { t } = useTranslation();
  const [question, setQuestion] = useState<Question | null>(null);
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => () => setQuestion(null), [scope]);

  // Refresh what the page shows by the time the work is done.
  const completeRef = useRef(onComplete);
  useEffect(() => {
    completeRef.current = onComplete;
  }, [onComplete]);
  const complete = useCallback(() => completeRef.current(), []);

  const { add, addingId, dialog: blockedDialog } = usePresetAdd(complete, scope);

  const rows = useMemo(() => {
    const agentKeys = agents.map((agent) => agent.key);
    return presets
      .map((preset) => ({
        preset,
        ...computePresetStatus(preset, managedSkills, agentKeys, existsInWorkspace),
      }))
      .filter(({ status }) => status !== "empty");
  }, [presets, managedSkills, agents, existsInWorkspace]);

  /** What there is to add or remove, and the words to ask with. */
  const plan = (kind: Question["kind"], preset: Preset) => {
    const pairs = managedSkills
      .filter((skill) => skill.preset_ids.includes(preset.id))
      .flatMap((skill) => agents
        .filter(({ key }) => existsInWorkspace(skill, key) === (kind === "remove"))
        .map(({ key }) => ({ skill, agentKey: key })));
    const affected = agents.filter(({ key }) => pairs.some(({ agentKey }) => agentKey === key));
    const others = alsoReadBy?.(affected.map(({ key }) => key)) ?? [];
    const skills = [...new Map(pairs.map(({ skill }) => [skill.id, skill.name])).values()];
    const message = [
      t(`presetActions.${kind}Message`, {
        count: skills.length,
        agents: affected.map((agent) => agent.display_name).join(", "),
      }),
      others.length > 0 &&
        t(kind === "remove" ? "sharedFolder.message" : "presetActions.sharedMessage", { agents: others.join(", ") }),
    ].filter(Boolean).join(" ");
    return { pairs, others, skills, message };
  };

  const remove = async (preset: Preset, pairs: SkillAgentPair[]) => {
    // Busy before asking, so a second click cannot start another removal.
    setRemovingId(preset.id);
    try {
      if (confirmRemove) {
        setConfirming(true);
        const confirmed = await confirmRemove(pairs).finally(() => setConfirming(false));
        if (!confirmed) return;
      }
      const failures: string[] = [];
      for (const { skill, agentKey } of pairs) {
        try { await onRemoveSkill(skill, agentKey); }
        catch (e) { failures.push(getErrorMessage(e, t("common.error"))); }
      }
      if (failures.length === 0) toast.success(t("presetActions.removedToast", { name: preset.name }));
      else toast.error(`${t("presetActions.partialFailedToast", { count: failures.length })} — ${failures[0]}`);
      await complete();
    } catch (error) {
      toast.error(getErrorMessage(error, t("common.error")));
    } finally {
      setRemovingId(null);
    }
  };

  const askAdd = (preset: Preset) => {
    const { others, message } = plan("add", preset);
    const proceed = () => add(preset, () => onAddPreset(preset));
    if (agents.length > 1 || others.length > 0) setQuestion({ kind: "add", preset, message, proceed });
    else void proceed();
  };

  const askRemove = (preset: Preset) => {
    const { pairs, skills, message } = plan("remove", preset);
    setQuestion({
      kind: "remove", preset, message,
      details: [...new Set(skills)],
      proceed: () => remove(preset, pairs),
    });
  };

  const dialogs = (
    <>
      {question && (
        <ConfirmDialog
          open
          title={t(`presetActions.${question.kind}Title`, { name: question.preset.name })}
          message={question.message}
          details={question.details}
          tone={question.kind === "remove" ? "danger" : "warning"}
          confirmLabel={t(`presetActions.${question.kind}`)}
          // The answer closes the dialog at once and the menu shows progress.
          onClose={() => setQuestion((current) => (current === question ? null : current))}
          onConfirm={async () => void question.proceed()}
        />
      )}
      {blockedDialog}
    </>
  );

  return {
    agents,
    rows,
    /** The preset being added or removed right now. */
    busyId: addingId ?? removingId,
    /** A dialog is open on top. */
    covered: question !== null || blockedDialog !== null || confirming,
    askAdd,
    askRemove,
    dialogs,
  };
}

export type PresetActions = ReturnType<typeof usePresetActions>;
