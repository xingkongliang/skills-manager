import { toast } from "sonner";
import type { TFunction } from "i18next";
import * as api from "./tauri";
import type { ManagedSkill, ToolInfo } from "./tauri";
import { getErrorMessage } from "./error";

/** Whether the skill is on the agent now: `targets` lists only what is on disk. */
export function isDeployedTo(skill: ManagedSkill, agentKey: string): boolean {
  return skill.targets.some((target) => target.tool === agentKey);
}

/**
 * Deploy each skill to each agent it is not on yet, and say how it went.
 * What an agent already has is left as it is.
 */
export async function deployMissing(
  skills: ManagedSkill[],
  agents: Pick<ToolInfo, "key">[],
  t: TFunction
): Promise<void> {
  let synced = 0;
  const failures: string[] = [];
  for (const skill of skills) {
    for (const agent of agents) {
      if (isDeployedTo(skill, agent.key)) continue;
      try {
        await api.syncSkillToTool(skill.id, agent.key);
        synced++;
      } catch (error) {
        failures.push(getErrorMessage(error, t("common.error")));
      }
    }
  }
  if (synced > 0) {
    toast.success(t("mySkills.batchSynced", { count: synced }));
  }
  if (failures.length > 0) {
    toast.error(`${t("mySkills.batchSyncFailed", { count: failures.length })} — ${failures[0]}`);
  }
}
