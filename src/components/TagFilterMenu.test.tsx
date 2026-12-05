// @vitest-environment jsdom
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TagFilterMenu } from "./TagFilterMenu";
import { UNTAGGED_FILTER } from "../lib/skillTags";
import { cleanup, mount, pills } from "../test-utils/mount";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

afterEach(cleanup);

const tags = ["alpha", "beta", "gamma"];

function render(props: Partial<Parameters<typeof TagFilterMenu>[0]> = {}) {
  const container = mount(
    <TagFilterMenu
      tags={tags}
      selected={new Set()}
      onToggle={() => {}}
      onClear={() => {}}
      hasUntagged
      {...props}
    />
  );
  const buttons = () => pills(container);
  const trigger = () => buttons()[0];
  const rows = () => buttons().slice(1);
  const open = () => act(() => trigger().click());
  return { container, buttons, trigger, rows, open };
}

describe("TagFilterMenu", () => {
  it("offers the untagged row first, then the tags themselves", () => {
    const menu = render();
    menu.open();
    expect(menu.rows().map((row) => row.textContent)).toEqual([
      "mySkills.tags.untagged",
      "alpha",
      "beta",
      "gamma",
    ]);
  });

  it("hides the untagged row when every skill is tagged", () => {
    // An untagged row over a list with no untagged skill filters to nothing.
    const menu = render({ hasUntagged: false });
    menu.open();
    expect(menu.rows()).toHaveLength(3);
  });

  it("shows each tag's skill count when given one", () => {
    const menu = render({ hasUntagged: false, counts: new Map([["alpha", 4]]) });
    menu.open();
    expect(menu.rows()[0].textContent).toBe("alpha4");
    expect(menu.rows()[1].textContent).toBe("beta");
  });

  it("counts the selected tags on the button", () => {
    expect(render({ selected: new Set(["alpha", UNTAGGED_FILTER]) }).trigger().textContent).toContain("2");
  });

  it("toggles a tag and the untagged filter through the same callback", () => {
    const onToggle = vi.fn();
    const menu = render({ onToggle });
    menu.open();
    act(() => menu.rows()[0].click());
    act(() => menu.rows()[2].click());
    expect(onToggle.mock.calls).toEqual([[UNTAGGED_FILTER], ["beta"]]);
  });

  it("clears through the clear row once a tag is selected", () => {
    const onClear = vi.fn();
    const menu = render({ selected: new Set(["alpha"]), onClear });
    menu.open();
    expect(menu.rows()[0].textContent).toBe("mySkills.tags.clear");
    act(() => menu.rows()[0].click());
    expect(onClear).toHaveBeenCalledTimes(1);
  });

  it("is disabled with nothing to offer, unless a stale selection needs clearing", () => {
    expect(render({ tags: [], hasUntagged: false }).trigger().disabled).toBe(true);
    cleanup();
    expect(
      render({ tags: [], hasUntagged: false, selected: new Set(["gone"]) }).trigger().disabled
    ).toBe(false);
  });

  it("only opens the tag menu where management is offered, closing itself first", () => {
    const onTagContextMenu = vi.fn();
    const plain = render();
    plain.open();
    act(() => {
      plain.rows()[1].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    });
    expect(onTagContextMenu).not.toHaveBeenCalled();

    cleanup();
    const managed = render({ onTagContextMenu });
    managed.open();
    act(() => {
      managed.rows()[1].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    });
    expect(onTagContextMenu).toHaveBeenCalledWith("alpha", expect.anything());
    expect(managed.buttons()).toHaveLength(1);
  });
});
