// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import { Home } from "./Home";

const app = vi.hoisted(() => ({
  loading: false, appError: null as string | null, managedSkills: [] as object[], projects: [],
}));
vi.mock("../context/AppContext", () => ({ useApp: () => app }));
vi.mock("react-router-dom", () => ({ Navigate: ({ to }: { to: string }) => to }));

afterEach(cleanup);

function opens(state: Partial<typeof app>) {
  Object.assign(app, { loading: false, appError: null, managedSkills: [] }, state);
  const text = mount(<Home />).textContent;
  cleanup();
  return text;
}

it("starts with the first steps only when the library is known to be empty", () => {
  expect(opens({ loading: true })).toBe("");
  expect(opens({})).toBe("/my-skills");
  expect(opens({ appError: "Failed to load skills" })).toBe("/global-workspace");
  expect(opens({ managedSkills: [{}] })).toBe("/global-workspace");
});
