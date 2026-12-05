export type PresetCoverage = "all" | "some" | "none";

type Member = { id: string; preset_ids: string[] };

/** How many of `skills` are in the preset. An empty list counts as "none". */
export function presetCoverage(skills: Member[], presetId: string): PresetCoverage {
  const members = skills.filter((skill) => skill.preset_ids.includes(presetId)).length;
  if (skills.length === 0 || members === 0) return "none";
  return members === skills.length ? "all" : "some";
}

/**
 * What the "All" switch does: with every skill already in the preset it
 * removes them all, otherwise it adds the ones that are missing.
 */
export function presetCoverageChange(
  skills: Member[],
  presetId: string
): { enabled: boolean; skillIds: string[] } {
  if (presetCoverage(skills, presetId) === "all") {
    return { enabled: false, skillIds: skills.map((skill) => skill.id) };
  }
  return {
    enabled: true,
    skillIds: skills.filter((skill) => !skill.preset_ids.includes(presetId)).map((skill) => skill.id),
  };
}
