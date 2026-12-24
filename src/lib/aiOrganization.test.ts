import { describe, expect, it } from "vitest";
import type { AiOrganizationFile, AiSkillAnalysis, ManagedSkill } from "./tauri";
import { groupSkillsByAi } from "./aiOrganization";

function skill(id: string, name = id): ManagedSkill {
  return {
    id,
    name,
    description: `${name} description`,
    source_type: "git",
    source_ref: null,
    source_ref_resolved: null,
    source_subpath: null,
    source_branch: null,
    source_revision: null,
    remote_revision: null,
    update_status: "up_to_date",
    last_checked_at: null,
    last_check_error: null,
    central_path: `/skills/${id}`,
    enabled: true,
    created_at: 0,
    updated_at: 0,
    status: "ok",
    targets: [],
    preset_ids: [],
    tags: [],
    note: "",
  };
}

function analysis(category: string, score: number): AiSkillAnalysis {
  return {
    category,
    score,
    summary: `${category} summary`,
    reason: `${category} reason`,
    model: "test-model",
    analyzedAt: 1_700_000_000_000,
  };
}

function organizationFile(skills: Record<string, AiSkillAnalysis>): AiOrganizationFile {
  return { schemaVersion: 1, customPrompt: "", updatedAt: 1_700_000_000_000, skills };
}

describe("groupSkillsByAi", () => {
  it("groups_by_category_sorts_and_marks_unclassified_last", () => {
    const skills = [
      skill("a", "Alpha"),
      skill("b", "Beta"),
      skill("c", "Gamma"),
      skill("d", "Delta"),
      skill("e", "Epsilon"),
    ];
    const file = organizationFile({
      a: analysis("Writing", 80),
      b: analysis("Writing", 95),
      c: analysis("Documentation", 90),
      e: analysis("Reference", 60),
    });

    const groups = groupSkillsByAi(skills, file);

    expect(
      groups.map((group) => [
        group.key,
        group.label,
        group.skills.map((entry) => entry.name),
        group.averageScore,
      ]),
    ).toEqual([
      ["Writing", "Writing", ["Beta", "Alpha"], 88],
      ["Documentation", "Documentation", ["Gamma"], 90],
      ["Reference", "Reference", ["Epsilon"], 60],
      ["__unclassified__", "__unclassified__", ["Delta"], null],
    ]);
  });

  it("ignores_unknown_ids_and_empty_categories", () => {
    const skills = [skill("a", "Alpha"), skill("b", "Beta"), skill("c", "Gamma")];
    const file = organizationFile({
      ghost: analysis("Writing", 99),
      a: analysis("   ", 70),
      b: analysis(" Writing ", 80),
      c: analysis("Writing", 90),
    });

    const groups = groupSkillsByAi(skills, file);

    expect(groups.map((group) => [group.key, group.skills.map((s) => s.id), group.averageScore])).toEqual([
      ["Writing", ["c", "b"], 85],
      ["__unclassified__", ["a"], 70],
    ]);
    expect(groups.flatMap((group) => group.skills.map((s) => s.id))).not.toContain("ghost");
  });

  it("returns_single_unclassified_group_without_file", () => {
    const skills = [skill("b", "Beta"), skill("a", "Alpha")];

    for (const file of [null, undefined]) {
      const groups = groupSkillsByAi(skills, file);
      expect(groups).toHaveLength(1);
      expect(groups[0].key).toBe("__unclassified__");
      expect(groups[0].label).toBe("__unclassified__");
      expect(groups[0].skills.map((entry) => entry.name)).toEqual(["Alpha", "Beta"]);
      expect(groups[0].averageScore).toBeNull();
    }
    expect(groupSkillsByAi([], null)).toEqual([]);
  });

  it("keeps_unscored_skills_last_and_out_of_the_average", () => {
    const skills = [
      skill("a", "Alpha"),
      skill("b", "Beta"),
      skill("c", "Gamma"),
      skill("d", "Delta"),
    ];
    const file = organizationFile({
      a: analysis("Writing", 120),
      b: analysis("Writing", 80),
      c: analysis("Writing", Number.NaN),
      d: analysis("Writing", 100),
    });

    const groups = groupSkillsByAi(skills, file);

    expect(groups).toHaveLength(1);
    expect(groups[0].skills.map((entry) => entry.name)).toEqual(["Delta", "Beta", "Alpha", "Gamma"]);
    expect(groups[0].averageScore).toBe(90);
  });
});
