import { missingSelections } from "./gitPreview";
import { getSkillSourceInfo } from "./skillSource";
import type { GitSkillPreview, ManagedSkill, SkillInstallItem } from "./tauri";

/** Library skills from a skills.sh source, however they were installed. */
export const skillsFromSource = (library: ManagedSkill[], source: string) =>
  library.filter((skill) => getSkillSourceInfo(skill).key === `repo:github.com/${source.toLowerCase()}`);

/** `owner/repo/<skill>`, lower case, for each skill installed from GitHub through the Git flow. */
export function gitMarketRefs(library: ManagedSkill[]): string[] {
  return library.flatMap((skill) => {
    const { key } = getSkillSourceInfo(skill);
    if (skill.source_type !== "git" || !key.startsWith("repo:github.com/")) return [];
    const repo = key.slice("repo:github.com/".length);
    const directory = skill.source_subpath?.split("/").pop();
    return [directory, skill.name].flatMap((id) => (id ? [`${repo}/${id.toLowerCase()}`] : []));
  });
}

/** The folder name the backend makes of a skill's name. */
const folderName = (name: string) =>
  name.split("/").pop()!.replace(/[<>:"\\|?*]/g, "_").replace(/[\s.]+$/, "").trim();

const isHidden = (path: string) => /(^|\/)\./.test(path);

/**
 * What "Install all" installs: the repository's skills the library lacks, each
 * name once. Repositories without a `skills/` folder often hold a copy per
 * agent (`.claude/skills/x`), and installing those would add `x-2`, `x-3`.
 *
 * A name whose folder another source's skill holds gets a number, as a single
 * install does: the backend would take over that skill if the content matched.
 */
export function missingItems(skills: GitSkillPreview[], library: ManagedSkill[], source: string): SkillInstallItem[] {
  const installed = skillsFromSource(library, source);
  const taken = new Set(library.map((skill) => skill.central_path.split(/[\\/]/).pop()!.toLowerCase()));
  const freeName = (name: string) => {
    let free = name;
    for (let i = 2; taken.has(free.toLowerCase()); i += 1) free = `${name}-${i}`;
    taken.add(free.toLowerCase());
    return free;
  };
  const named = skills.map((skill) => ({ ...skill, name: folderName(skill.name) || folderName(skill.rel_path) }));
  const rows = missingSelections(named, {
    label: "",
    url: "",
    installed: installed.map((skill) => skill.source_subpath),
  });
  const seen = new Set([
    ...installed.map((skill) => skill.name.toLowerCase()),
    ...rows.filter((row) => row.installed).map((row) => row.name.toLowerCase()),
  ]);
  return rows
    .filter((row) => row.selected)
    .sort((a, b) => Number(isHidden(a.rel_path)) - Number(isHidden(b.rel_path)))
    .filter(({ name }) => !seen.has(name.toLowerCase()) && seen.add(name.toLowerCase()))
    .map(({ rel_path, name }) => ({ rel_path, name: freeName(name) }));
}
