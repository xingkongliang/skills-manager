// @vitest-environment jsdom
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import { AgentDots, type AgentDot } from "./AgentDots";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
  initReactI18next: { type: "3rdParty", init: () => {} },
}));

afterEach(cleanup);

const agents = (deployed: string[], all = ["a", "b", "c", "d"]): AgentDot[] =>
  all.map((key) => ({ key, displayName: key.toUpperCase(), deployed: deployed.includes(key) }));
const icons = (node: HTMLElement) =>
  [...node.querySelectorAll<HTMLElement>("span[title]")].map((icon) => icon.title);
const trigger = (node: HTMLElement) =>
  node.querySelector<HTMLButtonElement>('[aria-label="agentDots.choose"]')!;
const switches = (node: HTMLElement) => [...node.querySelectorAll<HTMLButtonElement>('[role="switch"]')];
const click = (element: HTMLElement) => act(() => element.click());

it("shows only the agents that have the skill, however late they are listed", () => {
  expect(icons(mount(<AgentDots agents={agents(["d"])} limit={2} onToggle={vi.fn()} />))).toEqual(["D"]);
});

it("counts and names the agents that do not fit", () => {
  const node = mount(<AgentDots agents={agents(["a", "b", "c", "d"])} limit={2} onToggle={vi.fn()} />);
  expect(icons(node)).toEqual(["A", "B"]);
  expect(trigger(node).textContent).toBe("+2");
  expect(trigger(node).title).toBe("C, D");
});

it("says what the button is for while no agent has the skill", () => {
  expect(trigger(mount(<AgentDots agents={agents([])} onToggle={vi.fn()} />)).textContent).toBe("agentDots.add");
});

it("switches several agents without closing or opening the card", () => {
  const onToggle = vi.fn();
  const onCard = vi.fn();
  const node = mount(<div onClick={onCard}><AgentDots agents={agents(["a"])} limit={1} onToggle={onToggle} /></div>);
  click(trigger(node));
  expect(switches(node).map((s) => s.getAttribute("aria-checked"))).toEqual(["true", "false", "false", "false"]);
  click(switches(node)[0]);
  click(switches(node)[2]);
  expect(onToggle.mock.calls).toEqual([["a", false], ["c", true]]);
  expect(switches(node)).toHaveLength(4);
  expect(onCard).not.toHaveBeenCalled();
});

it("closes on Escape and on a click outside, and keeps both from a dialog on top", () => {
  const behind = vi.fn();
  window.addEventListener("keydown", behind);
  const onOpenChange = vi.fn();
  const ui = (covered: boolean) => (
    <AgentDots agents={agents(["a"])} onToggle={vi.fn()} covered={covered} onOpenChange={onOpenChange} />
  );
  const escape = () => act(() => {
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  });
  const press = () => act(() => {
    document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
  });

  const node = mount(ui(false));
  click(trigger(node));
  expect(onOpenChange).toHaveBeenLastCalledWith(true);
  escape();
  expect(switches(node)).toHaveLength(0);
  expect(onOpenChange).toHaveBeenLastCalledWith(false);
  expect(behind).not.toHaveBeenCalled();

  click(trigger(node));
  press();
  expect(switches(node)).toHaveLength(0);

  click(trigger(node));
  mount(ui(true));
  escape();
  press();
  expect(switches(node)).toHaveLength(4);
  expect(behind).toHaveBeenCalledOnce();
  window.removeEventListener("keydown", behind);
});

it("is not there without any agent", () => {
  expect(mount(<AgentDots agents={[]} onToggle={vi.fn()} />).innerHTML).toBe("");
});

it("reports closing only for a menu that was open", () => {
  const closed = vi.fn();
  const opened = vi.fn();
  const node = mount(<><AgentDots agents={agents(["a"])} onToggle={vi.fn()} onOpenChange={closed} />
    <AgentDots agents={agents(["b"])} onToggle={vi.fn()} onOpenChange={opened} /></>);
  click(node.querySelectorAll<HTMLElement>('[aria-label="agentDots.choose"]')[1]);
  mount(<></>);
  expect(closed).not.toHaveBeenCalled();
  expect(opened.mock.calls).toEqual([[true], [false]]);
});

it.each([
  ["below, to the left", { left: 600, right: 640, top: 100, bottom: 120 }, ["top-full", "right-0"], 292],
  ["to the right at the page's left edge", { left: 380, right: 400, top: 100, bottom: 120 }, ["top-full", "left-0"], 292],
  ["above at the page's bottom", { left: 600, right: 640, top: 560, bottom: 580 }, ["bottom-full", "right-0"], 292],
  ["no taller than the room there is", { left: 600, right: 640, top: 200, bottom: 420 }, ["top-full", "right-0"], 208],
])("opens where it fits: %s", (_, rect, classes, maxHeight) => {
  const page = { left: 220, right: 1100, top: 0, bottom: 640, width: 880, height: 640 };
  const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return (this.hasAttribute("data-page") ? page : rect) as DOMRect;
  });
  const node = mount(<div data-page><AgentDots agents={agents(["a"])} onToggle={vi.fn()} /></div>);
  click(trigger(node));
  const menu = switches(node)[0].closest<HTMLElement>(".absolute")!;
  expect(menu.className.split(" ")).toEqual(expect.arrayContaining(classes));
  expect(menu.style.maxHeight).toBe(`${maxHeight}px`);
  spy.mockRestore();
});

it("leaves an Escape that a dialog on top has claimed", () => {
  const node = mount(<AgentDots agents={agents(["a"])} onToggle={vi.fn()} />);
  click(trigger(node));
  const behind = vi.fn();
  window.addEventListener("keydown", behind);
  const event = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
  event.preventDefault();
  act(() => { document.body.dispatchEvent(event); });
  window.removeEventListener("keydown", behind);
  expect(switches(node)).toHaveLength(4);
  expect(behind).toHaveBeenCalledOnce();
});

it("has no button where nothing can be changed", () => {
  const node = mount(<AgentDots agents={agents(["a", "b", "c"])} limit={2} />);
  expect(node.querySelector("button")).toBeNull();
  expect(node.textContent).toMatch(/\+1$/);
});

it("marks an agent that has the skill but is gone", () => {
  const gone = [{ key: "x", displayName: "My Agent", deployed: true, unavailable: true }];
  const node = mount(<AgentDots agents={gone} onToggle={vi.fn()} />);
  expect(icons(node)).toEqual(["My Agent · common.agentUnavailable"]);
  expect(node.textContent).toBe("MA"); // no icon of its own
  click(trigger(node));
  expect(node.textContent).toContain("mySkills.agentToggleUnavailable");
});
