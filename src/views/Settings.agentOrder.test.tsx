// @vitest-environment jsdom
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import { Settings } from "./Settings";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(async (cmd: string) => (cmd === "get_central_repo_warnings" ? [] : null)),
  i18n: { t: (key: string) => key, i18n: { language: "en" } },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: async () => "1.0.0" }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({
  useTranslation: () => mocks.i18n,
  initReactI18next: { type: "3rdParty", init: () => {} },
}));
vi.mock("react-router-dom", () => ({ useNavigate: () => () => {} }));
vi.mock("../context/ThemeContext", () => ({ useThemeContext: () => ({ theme: "dark", setTheme: () => {} }) }));
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

const tool = (key: string, enabled: boolean) => ({
  key, display_name: key, installed: true, enabled, category: "coding", is_custom: false,
  skills_dir: `/${key}`, also_reads: [], read_by: [],
});
const app = {
  tools: [tool("Codex", true), tool("Amp", false), tool("Goose", false)],
  refreshTools: vi.fn(async () => {}), refreshManagedSkills: vi.fn(async () => {}),
};

afterEach(cleanup);

const names = (node: HTMLElement) =>
  (node.textContent!.match(/Codex|Amp|Goose/g) ?? []).filter((name, i, all) => all.indexOf(name) === i);
const button = (node: HTMLElement, title: string, index = 0) =>
  node.querySelectorAll<HTMLButtonElement>(`button[title="${title}"]`)[index];

it("lets only agents in use be dragged, and keeps a card in place when its switch is flipped", async () => {
  const node = mount(<Settings />);
  await act(async () => {});
  expect(names(node)).toEqual(["Codex", "Amp", "Goose"]);
  expect(node.querySelectorAll('[title="settings.dragToReorder"]')).toHaveLength(1);

  // The backend now lists Goose with the agents in use.
  await act(async () => button(node, "settings.enableAgent", 1).click());
  app.tools = [tool("Codex", true), tool("Goose", true), tool("Amp", false)];
  mount(<Settings />);
  expect(names(node)).toEqual(["Codex", "Amp", "Goose"]);
  expect(node.querySelectorAll('[title="settings.dragToReorder"]')).toHaveLength(2);

  cleanup();
  const reopened = mount(<Settings />);
  await act(async () => {});
  expect(names(reopened)).toEqual(["Codex", "Goose", "Amp"]);
});
