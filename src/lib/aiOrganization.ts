import type { AiOrganizationFile, ManagedSkill } from "./tauri";

export const UNCLASSIFIED_KEY = "__unclassified__";

export interface AiSkillGroup {
  key: string;
  label: string;
  skills: ManagedSkill[];
  averageScore: number | null;
}

/** A score from a result file is usable only when it is a finite 0-100 number. */
export function usableScore(analysis: { score?: unknown } | undefined): number | null {
  const score = analysis?.score;
  if (typeof score !== "number" || !Number.isFinite(score)) return null;
  if (score < 0 || score > 100) return null;
  return score;
}

export function groupSkillsByAi(
  skills: ManagedSkill[],
  file: AiOrganizationFile | null | undefined,
): AiSkillGroup[] {
  if (skills.length === 0) return [];
  const analyses = file?.skills ?? {};
  const groups = new Map<
    string,
    { key: string; entries: { skill: ManagedSkill; score: number | null; index: number }[] }
  >();

  skills.forEach((skill, index) => {
    const analysis = analyses[skill.id];
    const category = typeof analysis?.category === "string" ? analysis.category.trim() : "";
    const key = category || UNCLASSIFIED_KEY;
    let group = groups.get(key);
    if (!group) {
      group = { key, entries: [] };
      groups.set(key, group);
    }
    group.entries.push({ skill, score: usableScore(analysis), index });
  });

  return [...groups.values()]
    .map((group) => {
      const scored = group.entries.filter((entry) => entry.score !== null);
      const averageScore =
        scored.length > 0
          ? Math.round(
              scored.reduce((sum, entry) => sum + (entry.score as number), 0) / scored.length,
            )
          : null;
      const sorted = [...group.entries].sort((a, b) => {
        if (a.score !== b.score) {
          if (a.score === null) return 1;
          if (b.score === null) return -1;
          return b.score - a.score;
        }
        return a.skill.name.localeCompare(b.skill.name) || a.index - b.index;
      });
      return {
        key: group.key,
        label: group.key,
        skills: sorted.map((entry) => entry.skill),
        averageScore,
      };
    })
    .sort((a, b) => {
      const aLast = a.key === UNCLASSIFIED_KEY ? 1 : 0;
      const bLast = b.key === UNCLASSIFIED_KEY ? 1 : 0;
      if (aLast !== bLast) return aLast - bLast;
      if (a.skills.length !== b.skills.length) return b.skills.length - a.skills.length;
      return a.label.localeCompare(b.label);
    });
}
