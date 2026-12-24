// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import { NewRepoSkillsNotice } from "./NewRepoSkillsNotice";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), navigate: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-router-dom", () => ({ useNavigate: () => mocks.navigate }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, vars?: Record<string, unknown>) =>
      vars ? `${key} ${vars.repo} ${vars.count} ${vars.names}` : key,
  }),
}));

const repo = { url: "https://github.com/o/r/tree/dev", paths: ["skills/c", "skills/more/d"] };

beforeEach(() => {
  vi.clearAllMocks();
  mocks.invoke.mockImplementation(async (cmd: string) => (cmd === "get_new_repo_skills" ? [repo] : null));
});
afterEach(cleanup);

async function render() {
  const node = mount(<NewRepoSkillsNotice library={[]} />);
  await act(async () => {});
  return node;
}

it("names the new skills and opens the preview for them, installing nothing", async () => {
  const node = await render();
  expect(node.textContent).toContain("mySkills.newRepoSkills.message o/r 2 c, d");
  const choose = [...node.querySelectorAll("button")].find((b) => b.textContent?.includes("choose"))!;
  act(() => choose.click());
  expect(mocks.navigate).toHaveBeenCalledWith("/install?tab=git", { state: { gitPreview: repo } });
  expect(mocks.invoke.mock.calls.map(([cmd]) => cmd)).toEqual(["get_new_repo_skills"]);
});

it("disappears once dismissed", async () => {
  const node = await render();
  const dismiss = node.querySelector<HTMLButtonElement>('[aria-label="mySkills.newRepoSkills.dismiss"]')!;
  await act(async () => dismiss.click());
  expect(mocks.invoke).toHaveBeenCalledWith("dismiss_new_repo_skills", repo);
  expect(node.textContent).toBe("");
});
