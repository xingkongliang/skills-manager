// @vitest-environment jsdom
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { FilterMenu } from "./FilterMenu";
import type { ManagedSkill } from "../lib/tauri";
import { cleanup, mount, pills } from "../test-utils/mount";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
afterEach(cleanup);

const skill = (id: string, source_type: string, source_ref: string | null) =>
  ({ id, name: id, source_type, source_ref, source_ref_resolved: null, central_path: `/lib/${id}` }) as ManagedSkill;
const skills = [
  skill("a", "git", "https://github.com/o/one"),
  skill("b", "git", "https://github.com/o/one"),
  skill("c", "local", null),
];

function render(props: Partial<Parameters<typeof FilterMenu>[0]> = {}) {
  const onChange = vi.fn();
  const node = mount(
    <FilterMenu skills={skills} channels={new Set()} sources={new Set()} onChange={onChange} {...props} />
  );
  const row = (text: string) => pills(node).find((b) => b.textContent!.startsWith(text))!;
  act(() => pills(node)[0].click());
  return { node, onChange, row, rows: () => pills(node).slice(1).map((b) => b.textContent) };
}

it("lists both kinds with how many skills each has", () => {
  expect(render().rows()).toEqual([
    "mySkills.sourceFilter.local1",
    "mySkills.sourceFilter.git2",
    "o/one2",
    "mySkills.filterMenu.unknownSource1",
  ]);
});

it("adds and removes one filter without touching the other kind", () => {
  const { row, onChange } = render({ channels: new Set(["git"]), sources: new Set(["repo:github.com/o/one"]) });
  act(() => row("mySkills.sourceFilter.local").click());
  expect(onChange).toHaveBeenLastCalledWith(new Set(["git", "local"]), new Set(["repo:github.com/o/one"]));
  act(() => row("o/one").click());
  expect(onChange).toHaveBeenLastCalledWith(new Set(["git"]), new Set());
});

it("says on the button how many are on, and clears them together", () => {
  const { node, row, onChange } = render({ channels: new Set(["git"]), sources: new Set(["unknown"]) });
  expect(pills(node)[0].textContent).toBe("mySkills.filterMenu.label 2");
  act(() => row("mySkills.filterMenu.clear").click());
  expect(onChange).toHaveBeenCalledWith(new Set(), new Set());
  cleanup();
  expect(render().rows()).not.toContain("mySkills.filterMenu.clear");
});

it("keeps Escape to itself, so that a drawer behind it stays open", () => {
  const behind = vi.fn();
  window.addEventListener("keydown", behind);
  const { rows } = render();
  act(() => { document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); });
  expect(rows()).toEqual([]);
  expect(behind).not.toHaveBeenCalled();
  window.removeEventListener("keydown", behind);
});
