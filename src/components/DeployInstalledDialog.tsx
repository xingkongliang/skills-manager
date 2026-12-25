import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useApp } from "../context/AppContext";
import { deployMissing, isDeployedTo } from "../lib/deployMissing";
import { lastAgents, rememberAgents } from "../lib/lastAgents";
import type { ManagedSkill } from "../lib/tauri";
import { BatchSyncAgentDialog } from "./BatchSyncAgentDialog";

/**
 * Which agents get the skills that were just installed. Lives outside the
 * install page: a clone can take longer than the user stays there.
 */
export function DeployInstalledDialog() {
  const { managedSkills, skillsToDeploy, setSkillsToDeploy } = useApp();
  const skills = managedSkills.filter((skill) => skillsToDeploy.includes(skill.id));
  // Deleted since, or the library failed to load. Forget them rather than wait
  // unseen and open at some later refresh.
  const nothingToDeploy = skillsToDeploy.length > 0 && skills.length === 0;
  useEffect(() => {
    if (nothingToDeploy) setSkillsToDeploy([]);
  }, [nothingToDeploy, setSkillsToDeploy]);

  // Mounted per opening: what starts checked is decided once.
  return skills.length > 0 ? <PickAgents key={skillsToDeploy.join()} skills={skills} /> : null;
}

function PickAgents({ skills }: { skills: ManagedSkill[] }) {
  const { t } = useTranslation();
  const { tools, setSkillsToDeploy, refreshManagedSkills, refreshTools } = useApp();
  const [initialAgents] = useState(() => {
    const last = lastAgents();
    return tools
      .filter((tool) => last.includes(tool.key) && tool.installed && tool.enabled)
      .map((tool) => tool.key)
      .filter((key) => skills.some((skill) => !isDeployedTo(skill, key)));
  });

  return (
    <BatchSyncAgentDialog
      open
      skills={skills}
      tools={tools}
      initialAgents={initialAgents}
      title={
        skills.length === 1
          ? t("presetActions.addToAgentsTitle", { name: skills[0].name })
          : t("install.addToAgents.title", { count: skills.length })
      }
      description={t(initialAgents.length > 0 ? "install.addToAgents.lastUsed" : "install.addToAgents.description")}
      applyLabel={t("presetActions.add")}
      onClose={() => setSkillsToDeploy([])}
      onApply={async (agentKeys) => {
        rememberAgents(agentKeys);
        await deployMissing(skills, tools.filter((tool) => agentKeys.includes(tool.key)), t);
        await Promise.all([refreshManagedSkills(), refreshTools()]);
      }}
    />
  );
}
