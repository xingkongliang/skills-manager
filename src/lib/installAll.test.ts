import { describe, expect, it } from "vitest";
import { gitMarketRefs, missingItems, skillsFromSource } from "./installAll";
import type { ManagedSkill } from "./tauri";

const preview = (rel_path: string, name = rel_path.split("/").pop()!) => ({ rel_path, name, description: null });
const skill = (over: Partial<ManagedSkill>) =>
  ({
    name: "a",
    source_type: "git",
    source_ref: "https://github.com/O/R.git",
    source_ref_resolved: "https://github.com/O/R.git",
    source_subpath: "skills/a",
    central_path: "/library/a",
    ...over,
  }) as ManagedSkill;
const paths = (repo: Parameters<typeof missingItems>[0], library: ManagedSkill[]) =>
  missingItems(repo, library, "o/r").map((item) => item.rel_path);

describe("missingItems", () => {
  it("skips what is installed, also when it was renamed or has no recorded path", () => {
    const repo = [preview("a"), preview("moved", " b "), preview("c")];
    expect(paths(repo, [skill({ name: "renamed" }), skill({ name: "b", source_subpath: null })])).toEqual(["c"]);
  });

  it("takes one copy of each name, not the ones in agent folders", () => {
    const repo = [preview(".agents/skills/x"), preview(".claude/skills/x"), preview("plugins/x"), preview(".claude/skills/y")];
    expect(paths(repo, [])).toEqual(["plugins/x", ".claude/skills/y"]);
  });

  it("does not take the folder of another source's skill", () => {
    const other = skill({ source_type: "local", source_ref: "/tmp/a", source_ref_resolved: null, central_path: "C:\\library\\A" });
    const names = (repo: Parameters<typeof missingItems>[0]) => missingItems(repo, [other], "o/r").map((item) => item.name);
    expect(names([preview("x", " a ."), preview("b")])).toEqual(["a-2", "b"]);
    expect(names([preview("more/a", ".."), preview("b", ".")])).toEqual(["a-2", "b"]);
  });
});

it("finds a source's skills whichever way they were installed", () => {
  const library = [
    skill({}),
    skill({ source_type: "skillssh", source_ref: "o/r/b" }),
    skill({ source_ref_resolved: "https://github.com/o/other.git" }),
  ];
  expect(skillsFromSource(library, "o/R")).toEqual(library.slice(0, 2));
});

it("names Git installs the way the marketplace does", () => {
  expect([
    skill({ name: "Title" }),
    skill({ source_ref_resolved: "https://gitlab.com/o/r.git" }),
    skill({ source_type: "local", source_ref: "/tmp/a", source_ref_resolved: null }),
  ].flatMap(gitMarketRefs)).toEqual(["o/r/a", "o/r/title"]);
});
