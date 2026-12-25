import { describe, expect, it, vi } from "vitest";
import { diffDocuments } from "./tauri";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

describe("diffDocuments", () => {
  // The Rust command is `diff_documents(original: String, updated: String)`.
  it("calls the diff_documents command with both texts", async () => {
    invoke.mockResolvedValue({ too_large: false, alignment_cut_short: false, hunks: [] });
    await expect(diffDocuments("old", "new")).resolves.toEqual({ too_large: false, alignment_cut_short: false, hunks: [] });
    expect(invoke).toHaveBeenCalledWith("diff_documents", { original: "old", updated: "new" });
  });
});
