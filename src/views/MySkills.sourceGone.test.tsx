// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { toast } from "sonner";
import * as api from "../lib/tauri";
import type { ManagedSkill } from "../lib/tauri";
import { MySkills } from "./MySkills";

const fixture = vi.hoisted(() => ({
  skill: {
    id: "gone", name: "gone", description: null, source_type: "git",
    source_ref: "https://example.test/skills", source_ref_resolved: null,
    source_subpath: "skills/gone", source_branch: null, source_revision: "old",
    remote_revision: "new", update_status: "update_available", last_checked_at: null,
    last_check_error: null, central_path: "/fixture/gone", enabled: true,
    created_at: 1, updated_at: 1, status: "ok", targets: [], preset_ids: [], tags: [], note: "",
  },
  refresh: vi.fn(async () => {}),
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("react-router-dom", () => ({ useNavigate: () => vi.fn() }));
vi.mock("sonner", () => ({ toast: { info: vi.fn(), success: vi.fn(), error: vi.fn(), warning: vi.fn() } }));
vi.mock("../context/AppContext", () => {
  const managedSkills = [fixture.skill];
  return {
    useApp: () => ({
      managedSkills, tools: [], projects: [], presets: [],
      refreshManagedSkills: fixture.refresh, refreshPresets: fixture.refresh, refreshTools: fixture.refresh,
      refreshProjects: fixture.refresh, detailSkillId: null, heldBack: { ids: [], presetId: null }, setHeldBack: fixture.refresh,
    }),
    useOptionalApp: () => null,
  };
});
vi.mock("../hooks/useSkillViewMode", () => ({ useSkillViewMode: () => ["list", vi.fn(), false, vi.fn()] }));
vi.mock("../lib/tauri", () => ({
  getNewRepoSkills: vi.fn().mockResolvedValue([]),
  getAllTags: vi.fn(async () => []),
  gitBackupPendingConflicts: vi.fn(async () => []),
  getSettings: vi.fn(async () => null),
  gitBackupStatus: vi.fn(async () => null),
  updateSkill: vi.fn(),
}));
vi.mock("../components/CardActionMenu", () => ({
  CardActionMenu: ({ actions }: { actions: { key: string; onSelect: () => void }[] }) => (
    <>{actions.map((action) => <button key={action.key} data-action={action.key} onClick={(event) => { event.stopPropagation(); action.onSelect(); }}>{action.key}</button>)}</>
  ),
}));
let container: HTMLDivElement;
let root: Root;
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.clearAllMocks();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});
it("reports a removed upstream without an already-up-to-date toast", async () => {
  vi.mocked(api.updateSkill).mockResolvedValue({
    skill: { ...fixture.skill, update_status: "source_gone" } as ManagedSkill,
    content_changed: false, pending_removals: [], removal_approval: null, kept_copies: [],
  });
  await act(async () => root.render(<MySkills />));
  const refresh = container.querySelector<HTMLButtonElement>('[data-action="refresh"]');
  expect(refresh).not.toBeNull();
  await act(async () => refresh!.click());
  expect(api.updateSkill).toHaveBeenCalledWith("gone", undefined);
  expect(toast.info).toHaveBeenCalledWith("mySkills.updateStatus.sourceGone");
  expect(toast.info).not.toHaveBeenCalledWith("mySkills.updateActions.alreadyUpToDate");
  expect(toast.success).not.toHaveBeenCalled();
  expect(fixture.refresh).toHaveBeenCalled();
});
it("says when an edited agent copy stayed on the old version", async () => {
  vi.mocked(api.updateSkill).mockResolvedValue({
    skill: fixture.skill as ManagedSkill,
    content_changed: true, pending_removals: [], removal_approval: null, kept_copies: ["/agent/gone"],
  });
  await act(async () => root.render(<MySkills />));
  await act(async () => container.querySelector<HTMLButtonElement>('[data-action="refresh"]')!.click());
  expect(toast.success).toHaveBeenCalledWith("mySkills.updateActions.updated");
  expect(toast.warning).toHaveBeenCalledWith("mySkills.keptCopies");
});
