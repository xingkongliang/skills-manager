import { describe, expect, it } from "vitest";
import { getSkillSourceLinks, sourceCandidates } from "./skillSource";
import type { ManagedSkill } from "./tauri";

const skill = (id: string, source_ref: string | null, source_type = "git"): ManagedSkill => ({
  id,
  name: id,
  description: null,
  source_type,
  source_ref,
  source_ref_resolved: null,
  source_subpath: null,
  source_branch: null,
  source_revision: null,
  remote_revision: null,
  update_status: "local_only",
  last_checked_at: null,
  last_check_error: null,
  central_path: `/fixture/${id}`,
  enabled: true,
  created_at: 0,
  updated_at: 0,
  status: "ok",
  targets: [],
  preset_ids: [],
  tags: [], note: "",
});

describe("sourceCandidates", () => {
  it("offers one row per Source, with its skill count", () => {
    const skills = [
      skill("a", "https://github.com/owner/repo"),
      skill("b", "git@github.com:owner/repo.git"),
      skill("c", "https://github.com/other/repo"),
    ];
    expect(sourceCandidates(skills)).toEqual([
      { key: "repo:github.com/owner/repo", label: "owner/repo", count: 2 },
      { key: "repo:github.com/other/repo", label: "other/repo", count: 1 },
    ]);
  });

  it("puts the leftover bucket last, unlabelled", () => {
    const skills = [skill("a", "https://github.com/owner/repo"), skill("b", null, "well-known")];
    expect(sourceCandidates(skills).at(-1)).toEqual({ key: "unknown", label: null, count: 1 });
  });

  it("has nothing to offer for an empty list", () => {
    expect(sourceCandidates([])).toEqual([]);
  });
});

describe("getSkillSourceLinks", () => {
  const links = (source_type: string, source_ref: string | null, rest: Partial<ManagedSkill> = {}) =>
    getSkillSourceLinks({ ...skill("a", source_ref, source_type), ...rest });
  const href = (ref: string, rest: Partial<ManagedSkill> = {}) => links("git", ref, rest)?.primary.href;

  it("opens the skill's folder on GitHub, at its branch or else the installed commit", () => {
    const at = { source_subpath: "skills/my skill", source_revision: "abc" };
    expect(href("Owner/Repo", { ...at, source_branch: "feat/x" }))
      .toBe("https://github.com/Owner/Repo/tree/feat/x/skills/my%20skill");
    expect(href("Owner/Repo", at)).toBe("https://github.com/Owner/Repo/tree/abc/skills/my%20skill");
    expect(href("Owner/Repo", { source_subpath: "skills/a" })).toBe("https://github.com/Owner/Repo/tree/HEAD/skills/a");
    expect(href("Owner/Repo", { source_subpath: "skills\\a" })).toBe("https://github.com/Owner/Repo/tree/HEAD/skills/a");
    expect(href("Owner/Repo", { source_revision: "abc" })).toBe("https://github.com/Owner/Repo");
  });

  it.each([
    "git@github.com:owner/repo.git",
    "ssh://git@github.com:22/owner/repo.git",
    "https://user:p@ss@github.com/owner/repo.git",
    "https://github.com/owner/repo/tree/main/skills/a",
    "HTTPS://GitHub.com/owner/repo",
  ])("reduces %s to the repo's page", (ref) => {
    expect(href(ref)).toBe("https://github.com/owner/repo");
  });

  it("opens the repo itself on other hosts, without credentials", () => {
    expect(links("git", "http://me:token@git.example.com:3000/team/repo.git", { source_subpath: "skills/a" })?.primary)
      .toEqual({ href: "http://git.example.com:3000/team/repo", provider: "git.example.com", label: "git.example.com/team/repo" });
  });

  it("gives a skills.sh repo skill both its GitHub folder and its listing", () => {
    const at = { source_subpath: "skills/tdd", source_revision: "abc" };
    const expected = {
      primary: { href: "https://github.com/obra/superpowers/tree/abc/skills/tdd", provider: "GitHub", label: "obra/superpowers" },
      listingHref: "https://skills.sh/obra/superpowers/tdd",
    };
    expect(links("skillssh", "obra/superpowers/tdd", { ...at, source_ref_resolved: "https://github.com/obra/superpowers.git" })).toEqual(expected);
    // The resolved URL is missing after a restore from backup.
    expect(links("skillssh", "obra/superpowers/tdd", at)).toEqual(expected);
  });

  it("opens the listing of a skills.sh site skill, not the downloaded file", () => {
    const page = "https://skills.sh/site/example.com/demo";
    expect(links("well-known", page, { source_ref_resolved: "https://example.com/demo.zip" })).toEqual({
      primary: { href: page, provider: "skills.sh", label: "skills.sh/site/example.com/demo" }, listingHref: null,
    });
  });

  it("has nothing to open for a skill without a web source", () => {
    expect(getSkillSourceLinks(undefined)).toBeNull();
    for (const type of ["local", "import", "other"]) expect(links(type, "docs/skills")).toBeNull();
    expect(links("git", null)).toBeNull();
    // Aliases in ~/.ssh/config
    for (const host of ["github-work", "github.com-work"]) expect(links("git", `git@${host}:owner/repo.git`)).toBeNull();
  });
});
