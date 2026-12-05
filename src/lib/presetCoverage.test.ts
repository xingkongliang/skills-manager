import { describe, expect, it } from "vitest";
import { presetCoverage, presetCoverageChange } from "./presetCoverage";

const skill = (id: string, ...presetIds: string[]) => ({ id, preset_ids: presetIds });

describe("presetCoverage", () => {
  it("is all when every skill is in the preset", () => {
    expect(presetCoverage([skill("a", "p"), skill("b", "p", "q")], "p")).toBe("all");
  });

  it("is some when only part of the skills are in the preset", () => {
    expect(presetCoverage([skill("a", "p"), skill("b", "q")], "p")).toBe("some");
  });

  it("is none when no skill is in the preset", () => {
    expect(presetCoverage([skill("a", "q"), skill("b")], "p")).toBe("none");
  });

  it("is none for an empty list", () => {
    expect(presetCoverage([], "p")).toBe("none");
  });
});

describe("presetCoverageChange", () => {
  it("removes every skill when all are in the preset", () => {
    expect(presetCoverageChange([skill("a", "p"), skill("b", "p")], "p")).toEqual({
      enabled: false,
      skillIds: ["a", "b"],
    });
  });

  it("adds only the missing skills when some are in the preset", () => {
    expect(presetCoverageChange([skill("a", "p"), skill("b", "q"), skill("c")], "p")).toEqual({
      enabled: true,
      skillIds: ["b", "c"],
    });
  });

  it("adds every skill when none are in the preset", () => {
    expect(presetCoverageChange([skill("a"), skill("b", "q")], "p")).toEqual({
      enabled: true,
      skillIds: ["a", "b"],
    });
  });
});
