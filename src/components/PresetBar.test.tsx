// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { PresetActions } from "../hooks/usePresetActions";
import type { Preset } from "../lib/tauri";
import { PresetBar } from "./PresetBar";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string, values?: object) => values ? `${key} ${JSON.stringify(values)}` : key }),
  initReactI18next: { type: "3rdParty", init: () => {} },
}));

const row = (name: string, status: "active" | "partial" | "inactive", installed: number) => ({
  preset: { id: name, name, description: null, icon: null } as Preset, status, installed, total: 9,
});
let actions: PresetActions;
beforeEach(() => {
  actions = {
    agents: [{ key: "codex", display_name: "Codex" }],
    rows: [row("Everyday", "active", 9), row("Search", "partial", 3), row("Mobile", "inactive", 0)],
    busyId: null, covered: false, askAdd: vi.fn(), askRemove: vi.fn(), dialogs: <></>,
  };
});
afterEach(cleanup);

const chips = (node: HTMLElement) => Array.from(node.querySelectorAll<HTMLButtonElement>("button[aria-expanded]"));
const items = (node: HTMLElement) =>
  Array.from(node.querySelectorAll<HTMLButtonElement>("button:not([aria-expanded])"));
const click = (element: HTMLElement) => act(() => element.click());

it("says on each preset how much of it is there", () => {
  const node = mount(<PresetBar actions={actions} />);
  expect(chips(node).map((chip) => chip.textContent)).toEqual([
    "EverydaypresetActions.statusAll", "Search3/9", "MobilepresetActions.statusNone",
  ]);
});

it("opens a menu with what fits, and changes nothing before a choice in it", () => {
  const node = mount(<PresetBar actions={actions} />);
  const offered = chips(node).map((chip) => {
    click(chip);
    const labels = items(node).map((item) => item.textContent);
    click(chip);
    return labels;
  });
  expect(offered).toEqual([
    ["presetActions.remove"],
    ["presetActions.addRest", "presetActions.remove"],
    ["presetActions.add"],
  ]);
  expect(actions.askAdd).not.toHaveBeenCalled();
  expect(actions.askRemove).not.toHaveBeenCalled();

  click(chips(node)[1]);
  expect(node.textContent).toContain('presetActions.statusSome {"installed":3,"total":9}');
  click(items(node)[0]);
  expect(actions.askAdd).toHaveBeenCalledExactlyOnceWith(actions.rows[1].preset);
  expect(items(node)).toHaveLength(0);

  click(chips(node)[0]);
  click(items(node)[0]);
  expect(actions.askRemove).toHaveBeenCalledExactlyOnceWith(actions.rows[0].preset);
});

it("gives no number that several agents would not share", () => {
  actions.agents = [{ key: "codex", display_name: "Codex" }, { key: "cursor", display_name: "Cursor" }];
  const node = mount(<PresetBar actions={actions} />);
  expect(chips(node)[1].textContent).toBe("SearchpresetActions.statusPart");
});

it("closes a menu when the focus moves on to the next preset", () => {
  const node = mount(<PresetBar actions={actions} />);
  document.body.append(node);
  const [first, second] = chips(node);
  act(() => first.focus());
  click(first);
  act(() => items(node)[0].focus());
  expect(first.getAttribute("aria-expanded")).toBe("true");
  act(() => second.focus());
  expect(first.getAttribute("aria-expanded")).toBe("false");
});

it("takes no second order while one is carried out", () => {
  actions.busyId = "Search";
  const node = mount(<PresetBar actions={actions} />);
  click(chips(node)[2]);
  expect(items(node).map((item) => item.disabled)).toEqual([true]);
});

it("shows which agents the presets are for, and keeps the choice reachable without any", () => {
  const agents = [{ key: "codex", display_name: "Codex" }, { key: "cursor", display_name: "Cursor" }];
  const onChange = vi.fn();
  const node = mount(<PresetBar actions={actions} agentPicker={{ agents, selected: [], onChange }} />);
  expect(chips(node)[0].textContent).toBe("globalWorkspace.allAgents");
  click(chips(node)[0]);
  click(items(node).find((item) => item.textContent === "Cursor")!);
  expect(onChange).toHaveBeenCalledExactlyOnceWith(["cursor"]);

  actions.rows = [];
  const gone = mount(<PresetBar actions={actions} agentPicker={{ agents, selected: ["amp"], onChange }} />);
  expect(chips(gone).map((chip) => chip.textContent)).toEqual(["amp"]);
});

it("leaves out a picked agent that was turned off since", () => {
  const agents = [{ key: "codex", display_name: "Codex" }, { key: "cursor", display_name: "Cursor" }];
  const onChange = vi.fn();
  const node = mount(<PresetBar actions={actions} agentPicker={{ agents, selected: ["amp", "cursor"], onChange }} />);
  expect(chips(node)[0].textContent).toBe("Cursor");
  click(chips(node)[0]);
  click(items(node).find((item) => item.textContent === "Codex")!);
  expect(onChange).toHaveBeenCalledExactlyOnceWith(["cursor", "codex"]);
});

it("is not there without presets", () => {
  actions.rows = [];
  expect(mount(<PresetBar actions={actions} />).childElementCount).toBe(0);
});
