import { buildSourceGroups } from "./skillSource";
import type { GitSkillPreview, ManagedSkill } from "./tauri";

export type GitPreviewSelection = GitSkillPreview & { selected: boolean; installed?: boolean };

/** The preview's paths start below the repository's `skills/` when it has one. */
const previewPath = (path: string) => path.replace(/^skills?\//, "");

/**
 * The rows of the Git preview, all ticked. With `only` (skill directories
 * relative to the repository root) just those are, and they come first.
 */
export function previewSelections(
  skills: GitSkillPreview[],
  only?: string[]
): GitPreviewSelection[] {
  if (!only) return skills.map((skill) => ({ ...skill, selected: true }));
  const wanted = new Set(only.map(previewPath));
  return skills
    .map((skill) => ({ ...skill, selected: wanted.has(skill.rel_path) }))
    .sort((a, b) => Number(b.selected) - Number(a.selected));
}

/** A repository some skills in the library came from. */
export interface InstalledRepo {
  label: string;
  /** What the install page takes. May hold credentials: show `label` instead. */
  url: string;
  /** Directories of the installed skills; `null` when it is the whole repository. */
  installed: (string | null)[];
}

export function installedRepos(skills: ManagedSkill[]): InstalledRepo[] {
  return buildSourceGroups(skills).flatMap((group) => {
    if (group.kind !== "repo" || !group.label) return [];
    const urls = group.skills.flatMap(({ source_ref_resolved: clone, source_branch: branch }) => {
      if (!clone) return [];
      if (!branch) return [{ url: clone, branch }];
      // Only GitHub's `/tree/` form carries a branch. Any other URL would open the default one.
      return clone.startsWith("https://github.com/")
        ? [{ url: `${clone.replace(/\.git$/, "")}/tree/${branch}`, branch }]
        : [];
    });
    const from = urls.find((u) => !u.branch) ?? urls[0];
    return from
      ? [{ label: group.label, url: from.url, installed: group.skills.map((s) => s.source_subpath) }]
      : [];
  });
}

/** The rows for a repository installed from before: what is missing is ticked, and comes first. */
export function missingSelections(
  skills: GitSkillPreview[],
  { installed }: InstalledRepo
): GitPreviewSelection[] {
  const have = new Set(installed.map((path) => path && previewPath(path)));
  return skills
    .map((skill) => {
      const isInstalled = have.has(skill.rel_path) || (skills.length === 1 && have.has(null));
      return { ...skill, selected: !isInstalled, installed: isInstalled };
    })
    .sort((a, b) => Number(b.selected) - Number(a.selected));
}
