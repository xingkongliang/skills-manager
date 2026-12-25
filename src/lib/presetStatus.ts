import type { TFunction } from "i18next";
import type { ManagedSkill, Preset } from "./tauri";

export type PresetStatus = "active" | "partial" | "inactive" | "empty";

export interface PresetStatusResult {
  status: PresetStatus;
  /** Skills that are on every one of the agents. */
  installed: number;
  total: number;
}

/** How much of a preset the agents have. */
export function computePresetStatus(
  preset: Preset,
  skills: ManagedSkill[],
  agentKeys: string[],
  existsInWorkspace: (skill: ManagedSkill, agentKey: string) => boolean
): PresetStatusResult {
  const presetSkills = skills.filter((s) => s.preset_ids.includes(preset.id));
  if (presetSkills.length === 0 || agentKeys.length === 0) {
    return { status: "empty", installed: 0, total: 0 };
  }
  const total = presetSkills.length;
  let installed = 0;
  let anyCopy = false;
  for (const skill of presetSkills) {
    const deployed = agentKeys.filter((agentKey) => existsInWorkspace(skill, agentKey)).length;
    if (deployed > 0) anyCopy = true;
    if (deployed === agentKeys.length) installed++;
  }
  if (installed === total) return { status: "active", installed, total };
  // A skill that reached some of the agents but not all of them is not
  // installed — but it is not absent either. Reporting it inactive would hide
  // a half-applied preset behind the same words as one that was never applied.
  return { status: anyCopy ? "partial" : "inactive", installed, total };
}

/** The same in words, for `agentCount` agents. */
export function presetStatusText(
  t: TFunction,
  { status, installed, total }: PresetStatusResult,
  agentCount: number
): string {
  if (status === "active") return t("presetActions.statusAll");
  if (status === "inactive") return t("presetActions.statusNone");
  if (agentCount === 1) return t("presetActions.statusSome", { installed, total });
  if (installed === 0) return t("presetActions.statusSomeAgents");
  return t("presetActions.statusEveryAgent", { installed, total, agents: agentCount });
}
