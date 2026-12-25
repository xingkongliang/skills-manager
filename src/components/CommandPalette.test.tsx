// @vitest-environment jsdom
import { act, useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import { CommandPalette } from "./CommandPalette";

const navigate = vi.hoisted(() => vi.fn());
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
  initReactI18next: { type: "3rdParty", init: () => {} },
}));
vi.mock("react-router-dom", () => ({ useNavigate: () => navigate }));

const agent = (key: string, display_name: string, enabled = true, installed = true) =>
  ({ key, display_name, enabled, installed, icon: null });
const app = {
  managedSkills: [] as { id: string; name: string; description: string }[], presets: [], projects: [],
  tools: [agent("claude_code", "Claude Code"), agent("codex", "Codex"), agent("kiro", "Kiro", false), agent("amp", "Amp", true, false)],
  openSkillDetailById: vi.fn(), closeSkillDetail: vi.fn(),
};
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

function Host() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button onClick={() => setOpen(true)}>search</button>
      <CommandPalette open={open} onOpenChange={setOpen} />
    </>
  );
}

const options = (node: HTMLElement) =>
  [...node.querySelectorAll('[role="option"]')].map((option) => option.textContent);
const type = (node: HTMLElement, value: string) => act(() => {
  const input = node.querySelector("input")!;
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
});
const press = (target: EventTarget, init: KeyboardEventInit) =>
  act(() => { target.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init })); });

beforeEach(() => {
  navigate.mockClear();
  Element.prototype.scrollIntoView = () => {};
});
afterEach(cleanup);

const openByButton = () => {
  const node = mount(<Host />);
  act(() => node.querySelector("button")!.click());
  return node;
};

it("opens an agent's page by the agent's name", () => {
  const node = openByButton();
  type(node, "code");
  expect(options(node)).toEqual(["Claude Code", "Codex"]);
  press(node.querySelector("input")!, { key: "ArrowDown" });
  press(node.querySelector("input")!, { key: "Enter" });
  expect(navigate).toHaveBeenCalledWith("/global-workspace/codex");
  expect(node.querySelector('[role="dialog"]')).toBeNull();
});

it("leaves out agents that are off or not on this computer", () => {
  const node = openByButton();
  expect(options(node)).not.toContain("Kiro");
  expect(options(node)).not.toContain("Amp");
});

it("reaches the backup page", () => {
  const node = openByButton();
  type(node, "backup");
  act(() => node.querySelector<HTMLElement>('[role="option"]')!.click());
  expect(navigate).toHaveBeenCalledWith("/backup");
});

it("opens and closes by the shortcut, and starts empty again", () => {
  const node = mount(<Host />);
  press(window, { key: "k", metaKey: true });
  type(node, "codex");
  press(window, { key: "k", metaKey: true });
  expect(node.querySelector('[role="dialog"]')).toBeNull();
  press(window, { key: "k", metaKey: true });
  expect(node.querySelector("input")!.value).toBe("");
});

it("lists skills by name before those that only mention the word", () => {
  app.managedSkills = [
    ...Array.from({ length: 9 }, (_, i) => ({ id: `d${i}`, name: `a${i}`, description: "drafts a pdf" })),
    { id: "pdf", name: "pdf", description: "" },
  ];
  const node = openByButton();
  type(node, "pdf");
  expect(options(node)[0]).toBe("pdf");
  expect(options(node)).toHaveLength(8);
  app.managedSkills = [];
});
