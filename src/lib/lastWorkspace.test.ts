// @vitest-environment jsdom
import { beforeEach, expect, it } from "vitest";
import { lastWorkspace, rememberWorkspace } from "./lastWorkspace";
import type { Project } from "./tauri";

const projects = [{ id: "p1" }] as Project[];
beforeEach(() => localStorage.clear());

it("starts on the overview the first time", () => {
  expect(lastWorkspace(projects)).toBe("/global-workspace");
});

it("returns to the last workspace, whatever was opened after it", () => {
  for (const workspace of ["/global-workspace/codex", "/project/p1"]) {
    rememberWorkspace(workspace);
    rememberWorkspace("/settings");
    expect(lastWorkspace(projects)).toBe(workspace);
  }
});

it("does not return to a project that is gone", () => {
  rememberWorkspace("/project/p1");
  expect(lastWorkspace([])).toBe("/global-workspace");
});
