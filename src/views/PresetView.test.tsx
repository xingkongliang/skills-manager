// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import { PresetView } from "./PresetView";

const app = vi.hoisted(() => ({ loading: false, presets: [{ id: "p1", name: "Work" }] }));
const route = vi.hoisted(() => ({ presetId: "p1" }));
vi.mock("../context/AppContext", () => ({ useApp: () => app }));
vi.mock("./MySkills", () => ({ MySkills: ({ preset }: { preset: { name: string } }) => preset.name }));
vi.mock("react-router-dom", () => ({
  useParams: () => route,
  Navigate: ({ to }: { to: string }) => to,
}));

afterEach(cleanup);

it("shows the preset, waits while loading, and leaves one that is gone", () => {
  expect(mount(<PresetView />).textContent).toBe("Work");
  cleanup();
  route.presetId = "deleted";
  app.loading = true;
  expect(mount(<PresetView />).textContent).toBe("");
  cleanup();
  app.loading = false;
  expect(mount(<PresetView />).textContent).toBe("/my-skills");
});
