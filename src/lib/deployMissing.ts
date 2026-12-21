import { toast } from "sonner";
import type { TFunction } from "i18next";
import * as api from "./tauri";
import type { ManagedSkill, ToolInfo } from "./tauri";

const normalize = (path: string) => path.replace(/\\/g, "/").replace(/\/+$/, "");

/**
 * Whether the skill is deployed where the agent reads it now. A record left
 * at the agent's old folder, after it was pointed elsewhere, does not count.
 * Compared as text: a folder reached under another spelling counts as
 * missing, and deploying it again keeps it where it is, as it is if it matches
 * the library's current version, refreshed if not.
 */
export function isDeployedTo(
  skill: ManagedSkill,
  agent: Pick<ToolInfo, "key" | "skills_dir">
): boolean {
  const root = `${normalize(agent.skills_dir)}/`;
  return skill.targets.some(
    (target) => target.tool === agent.key && normalize(target.target_path).startsWith(root)
  );
}

/**
 * Deploy each skill to each agent it is not on yet, and say how it went.
 * What an agent already has is left as it is.
 */
export async function deployMissing(
  skills: ManagedSkill[],
  agents: Pick<ToolInfo, "key" | "skills_dir">[],
  t: TFunction
): Promise<void> {
  let synced = 0;
  let failed = 0;
  for (const skill of skills) {
    for (const agent of agents) {
      if (isDeployedTo(skill, agent)) continue;
      try {
        await api.syncSkillToTool(skill.id, agent.key);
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
