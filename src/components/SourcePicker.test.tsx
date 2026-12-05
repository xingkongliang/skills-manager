// @vitest-environment jsdom
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SourcePicker } from "./SourcePicker";
import { CHANNEL_ORDER } from "../lib/skillChannels";
import type { SkillSourceCandidate } from "../lib/skillSource";
import { cleanup, mount, pills } from "../test-utils/mount";

// Echoing the key back is enough to assert which label each row got.
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

afterEach(cleanup);

const candidateList: SkillSourceCandidate[] = [
  { key: "repo:a", label: "owner/repo", count: 12 },
  { key: "unknown", label: null, count: 2 },
];

function render(props: Partial<Parameters<typeof SourcePicker>[0]> = {}) {
  const container = mount(
    <SourcePicker
      channels={[...CHANNEL_ORDER]}
      selectedChannels={new Set()}
      onToggleChannel={() => {}}
      candidates={candidateList}
      selected={new Set()}
      onChange={() => {}}
      onClear={() => {}}
      {...props}
    />
  );
  // The trigger is the first button; everything after it lives in the menu.
  const buttons = () => pills(container);
  const trigger = () => buttons()[0];
  const rows = () => buttons().slice(1);
  const open = () => act(() => trigger().click());
  const section = (title: string) =>
    Array.from(container.querySelectorAll(`[role="group"][aria-label="${title}"] button`)).map(
      (row) => row.textContent
    );
  return { container, buttons, trigger, rows, open, section };
}

describe("SourcePicker", () => {
  it("is disabled when the list holds nothing to pick", () => {
    expect(render({ channels: [], candidates: [] }).trigger().disabled).toBe(true);
  });

  it("counts picked Types and Locations together on the button", () => {
    const picker = render({ selectedChannels: new Set(["git"]), selected: new Set(["repo:a"]) });
    expect(picker.trigger().textContent).toContain("2");
    expect(render().trigger().textContent).toBe("mySkills.sourcePicker.label");
  });

  it("lists the channels under Type, in the order given", () => {
    const picker = render();
    picker.open();
    expect(picker.section("mySkills.sourcePicker.type")).toEqual([
      "mySkills.sourceFilter.local",
      "mySkills.sourceFilter.import",
      "mySkills.sourceFilter.git",
      "mySkills.sourceFilter.skillssh",
    ]);
  });

  it("names the site channel and shows an unknown one as its raw source_type", () => {
    // Dropping an unknown channel would look like the filter cannot reach those skills.
    const picker = render({ channels: ["well-known", "zz-legacy"] });
    picker.open();
    expect(picker.section("mySkills.sourcePicker.type")).toEqual([
      "mySkills.sourceFilter.website",
      "zz-legacy",
    ]);
  });

  it("lists every location under Location, with its skill count", () => {
    const picker = render();
    picker.open();
    expect(picker.section("mySkills.sourcePicker.location")).toEqual([
      "owner/repo12",
      "mySkills.sourcePicker.unknownSource2",
    ]);
  });

  it("marks the picked rows, and only those", () => {
    const picker = render({ selectedChannels: new Set(["git"]), selected: new Set(["unknown"]) });
    picker.open();
    const pressed = picker
      .rows()
      .filter((row) => row.getAttribute("aria-pressed") === "true")
      .map((row) => row.textContent);
    expect(pressed).toEqual(["mySkills.sourceFilter.git", "mySkills.sourcePicker.unknownSource2"]);
  });

  it("reports a clicked channel through its own callback", () => {
    const onToggleChannel = vi.fn();
    const picker = render({ onToggleChannel });
    picker.open();
    act(() => picker.rows()[1].click());
    expect(onToggleChannel).toHaveBeenCalledWith("import");
  });

  it("reports the location that was clicked, on top of what was already picked", () => {
    const onChange = vi.fn();
    const picker = render({ selected: new Set(["unknown"]), onChange });
    picker.open();
    // Clear row, four channels, then the locations.
    act(() => picker.rows()[5].click());
    expect(onChange).toHaveBeenCalledWith(new Set(["unknown", "repo:a"]));
  });

  it("offers a clear row only once something is picked", () => {
    const empty = render();
    empty.open();
    expect(empty.rows().map((row) => row.textContent)).not.toContain("mySkills.sourcePicker.clear");

    cleanup();
    const onClear = vi.fn();
    const picked = render({ selectedChannels: new Set(["git"]), onClear });
    picked.open();
    expect(picked.rows()[0].textContent).toBe("mySkills.sourcePicker.clear");
    act(() => picked.rows()[0].click());
    expect(onClear).toHaveBeenCalledTimes(1);
  });

  it("closes the menu on Escape", () => {
    const picker = render();
    picker.open();
    expect(picker.rows().length).toBeGreaterThan(0);
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(picker.buttons()).toHaveLength(1);
  });

  it("filters both sections through the search field once the list is long", () => {
    const many = Array.from({ length: 9 }, (_, index) => ({
      key: `repo:${index}`,
      label: `owner/repo-${index}`,
      count: 1,
    }));
    const picker = render({ candidates: many });
    picker.open();
    const input = picker.container.querySelector("input") as HTMLInputElement;
    expect(input).not.toBeNull();
    act(() => {
      const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
      setValue?.call(input, "repo-3");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(picker.rows().map((row) => row.textContent)).toEqual(["owner/repo-31"]);
  });
});
