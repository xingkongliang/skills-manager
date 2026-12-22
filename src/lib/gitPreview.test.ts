import { describe, expect, it } from "vitest";
import { installedRepos, missingSelections, previewSelections } from "./gitPreview";
import type { ManagedSkill } from "./tauri";

const skills = ["a", "more/c", "c"].map((rel_path) => ({ rel_path, name: rel_path, description: null }));
const ticked = (only?: string[]) =>
  previewSelections(skills, only).filter((s) => s.selected).map((s) => s.rel_path);

describe("previewSelections", () => {
  it("ticks everything by default, in the given order", () => {
    expect(ticked()).toEqual(["a", "more/c", "c"]);
  });

  it("ticks only the requested directories and puts them first", () => {
    expect(ticked(["skills/c"])).toEqual(["c"]);
    expect(ticked(["skills/more/c"])).toEqual(["more/c"]);
    expect(ticked(["c"])).toEqual(["c"]);
    expect(previewSelections(skills, ["skills/c"])[0].rel_path).toBe("c");
    expect(ticked(["skills/gone"])).toEqual([]);
  });

  it("does not take a nested skills folder for the outer one", () => {
    const nested = ["x", "skills/x"].map((rel_path) => ({ rel_path, name: "x", description: null }));
    const rows = previewSelections(nested, ["skills/x"]).filter((s) => s.selected);
    expect(rows.map((s) => s.rel_path)).toEqual(["x"]);
  });
});

const from = (source_ref_resolved: string | null, source_subpath: string | null, source_branch: string | null = null) =>
  ({ source_type: "git", source_ref: source_ref_resolved, source_ref_resolved, source_subpath, source_branch }) as ManagedSkill;

describe("installedRepos", () => {
  it("lists each repository once, without credentials in its label", () => {
    const repos = installedRepos([
      from("https://me:secret@git.example.com/o/private.git", "skills/a"),
      from("https://github.com/o/r.git", "skills/a", "dev"),
      from("git@github.com:O/R.git", "skills/b"),
      { ...from("/tmp/local", null), source_type: "local" },
    ]);
    expect(repos.map((repo) => repo.label)).toEqual(["o/r", "git.example.com/o/private"]);
    // Prefers the default branch, and counts the skills of both.
    expect(repos[0].url).toBe("git@github.com:O/R.git");
    expect(repos[0].installed).toEqual(["skills/a", "skills/b"]);
  });

  it("keeps the branch, or leaves the repository out when no URL can carry it", () => {
    expect(installedRepos([from("https://github.com/o/r.git", "a", "dev")])[0].url)
      .toBe("https://github.com/o/r/tree/dev");
    // Would open the default branch instead.
    expect(installedRepos([from("https://gitlab.com/o/r.git", "a", "dev")])).toEqual([]);
  });
});

describe("missingSelections", () => {
  const rows = (installed: (string | null)[], list = skills) =>
    missingSelections(list, { label: "", url: "", installed }).map((s) => [s.rel_path, s.selected]);

  it("ticks what is not installed yet and puts it first", () => {
    expect(rows(["skills/a"])).toEqual([["more/c", true], ["c", true], ["a", false]]);
  });

  it("knows a repository that is one skill", () => {
    expect(rows([null], [skills[0]])).toEqual([["a", false]]);
  });
});
