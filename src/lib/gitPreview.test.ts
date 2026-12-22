import { describe, expect, it } from "vitest";
import { previewSelections } from "./gitPreview";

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
