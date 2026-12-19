import { toast } from "sonner";
import type { TFunction } from "i18next";
import * as api from "./tauri";
import type { ManagedSkill } from "./tauri";

/**
 * Deploy each skill to each agent it is not on yet, and say how it went.
 * What an agent already has is left as it is.
 */
export async function deployMissing(
  skills: ManagedSkill[],
  agentKeys: string[],
  t: TFunction
): Promise<void> {
  let synced = 0;
  let failed = 0;
  for (const skill of skills) {
    for (const agentKey of agentKeys) {
      if (skill.targets.some((target) => target.tool === agentKey)) continue;
      try {
        await api.syncSkillToTool(skill.id, agentKey);
        synced++;
      } catch {
        failed++;
      }
    }
  }
  if (synced > 0) {
    toast.success(t("mySkills.batchSynced", { count: synced }));
  }
  if (failed > 0) {
    toast.error(t("mySkills.batchSyncFailed", { count: failed }));
  }
}
