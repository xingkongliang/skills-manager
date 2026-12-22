import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useApp } from "../context/AppContext";
import { deployMissing } from "../lib/deployMissing";
import { BatchSyncAgentDialog } from "./BatchSyncAgentDialog";

const ALL_SKILLS = "";

interface Props {
  onClose: () => void;
}

/**
 * The step after a restore: a restore writes nothing to the agents' folders,
 * and no launch deploys a preset any more, so ask which skills (the library or
 * one preset) to add to which agents. Skipping leaves every agent as it is.
 */
export function RestoreDeployDialog({ onClose }: Props) {
  const { t } = useTranslation();
  const { managedSkills, presets, tools, refreshManagedSkills, refreshTools } = useApp();
  const [presetId, setPresetId] = useState(ALL_SKILLS);
  const nothingToDeploy = managedSkills.length === 0;

  // An empty restore (or a failed refresh) has nothing to offer. Close rather
  // than wait unseen and open over an unrelated install later.
  useEffect(() => {
    if (nothingToDeploy) onClose();
  }, [nothingToDeploy, onClose]);

  const skills =
    presetId === ALL_SKILLS
      ? managedSkills
      : managedSkills.filter((skill) => skill.preset_ids.includes(presetId));

  return (
    <BatchSyncAgentDialog
      open={!nothingToDeploy}
      skills={skills}
      tools={tools}
      title={t("restoreDeploy.title")}
      description={t("restoreDeploy.description")}
      cancelLabel={t("restoreDeploy.skip")}
      header={
        <select
          value={presetId}
          onChange={(event) => setPresetId(event.target.value)}
          aria-label={t("restoreDeploy.skillsLabel")}
          className="app-input mb-3 h-9 w-full bg-background"
        >
          <option value={ALL_SKILLS}>
            {t("restoreDeploy.allSkills", { count: managedSkills.length })}
          </option>
          {presets
            .filter((preset) => preset.skill_count > 0)
            .map((preset) => (
              <option key={preset.id} value={preset.id}>
                {t("restoreDeploy.preset", { name: preset.name, count: preset.skill_count })}
              </option>
            ))}
        </select>
      }
      onClose={onClose}
      onApply={async (agentKeys) => {
        await deployMissing(
          skills,
          tools.filter((tool) => agentKeys.includes(tool.key)),
          t
        );
        await Promise.all([refreshManagedSkills(), refreshTools()]);
      }}
    />
  );
}
