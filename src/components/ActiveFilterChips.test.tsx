// @vitest-environment jsdom
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ActiveFilterChips } from "./ActiveFilterChips";
import { activeFilterList } from "../lib/activeFilters";
import { UNTAGGED_FILTER } from "../lib/skillTags";
import { cleanup, mount, pills } from "../test-utils/mount";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

afterEach(cleanup);

const t = (key: string) => key;

function filters(overrides: Partial<Parameters<typeof activeFilterList>[0]> = {}) {
  return activeFilterList({
    t,
    channels: new Set(),
    onRemoveChannel: () => {},
    sources: new Set(),
    sourceLabels: new Map(),
    onRemoveSource: () => {},
    tags: new Set(),
    onRemoveTag: () => {},
    ...overrides,
  });
}

describe("activeFilterList", () => {
  it("lists Type, then Location, then Tags", () => {
    const list = filters({
      channels: new Set(["git"]),
      sources: new Set(["repo:a"]),
      sourceLabels: new Map([["repo:a", "owner/repo"]]),
      tags: new Set(["docs"]),
    });
    expect(list.map((filter) => filter.label)).toEqual([
      "mySkills.sourceFilter.git",
      "owner/repo",
      "docs",
    ]);
  });

  it("names a location it has no label for, and the untagged filter", () => {
    const list = filters({ sources: new Set(["gone"]), tags: new Set([UNTAGGED_FILTER]) });
    expect(list.map((filter) => filter.label)).toEqual([
      "mySkills.sourcePicker.unknownSource",
      "mySkills.tags.untagged",
    ]);
  });

  it("removes each value through its own filter's callback", () => {
    const onRemoveChannel = vi.fn();
    const onRemoveSource = vi.fn();
    const onRemoveTag = vi.fn();
    const list = filters({
      channels: new Set(["git"]),
      onRemoveChannel,
      sources: new Set(["repo:a"]),
      onRemoveSource,
      tags: new Set(["docs"]),
      onRemoveTag,
    });
    list.forEach((filter) => filter.onRemove());
    expect(onRemoveChannel).toHaveBeenCalledWith("git");
    expect(onRemoveSource).toHaveBeenCalledWith("repo:a");
    expect(onRemoveTag).toHaveBeenCalledWith("docs");
  });
});

describe("ActiveFilterChips", () => {
  it("renders nothing while no filter is set", () => {
    const container = mount(<ActiveFilterChips filters={[]} onClearAll={() => {}} />);
    expect(container.innerHTML).toBe("");
  });

  it("removes one chip, or clears them all", () => {
    const onRemove = vi.fn();
    const onClearAll = vi.fn();
    const container = mount(
      <ActiveFilterChips
        filters={[{ key: "tag:docs", label: "docs", onRemove }]}
        onClearAll={onClearAll}
      />
    );
    const [remove, clearAll] = pills(container);
    expect(remove.getAttribute("aria-label")).toBe("mySkills.activeFilters.remove");
    act(() => remove.click());
    act(() => clearAll.click());
    expect(onRemove).toHaveBeenCalledTimes(1);
    expect(onClearAll).toHaveBeenCalledTimes(1);
  });
});
