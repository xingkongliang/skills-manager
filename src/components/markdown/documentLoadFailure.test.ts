import { describe, expect, it } from "vitest";
import { documentLoadFailure } from "./documentLoadFailure";

describe("documentLoadFailure", () => {
  it("tells an oversized document apart from a missing one", () => {
    expect(documentLoadFailure({ kind: "too_large", message: "File is too large" })).toBe("too_large");
    expect(documentLoadFailure({ kind: "not_found", message: "No documentation file found" })).toBe("missing");
    expect(documentLoadFailure(new Error("boom"))).toBe("missing");
  });
});
