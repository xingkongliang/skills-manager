import { describe, expect, it } from "vitest";
import { diffExceedsBudget } from "./diffBudget";

// The same boundaries as the tests of `document_too_large` in
// src-tauri/src/core/document_diff/budget.rs: the two checks must agree.
const lines = (n: number) => Array(n).fill("x").join("\n");

describe("diffExceedsBudget", () => {
  it("is past the budget over 4,000 lines in total", () => {
    // 3,999 + 1 lines: 4,000 lines, 8,000 cells.
    expect(diffExceedsBudget(lines(3_999), lines(1))).toBe(false);
    // 4,000 + 1 lines: 4,001.
    expect(diffExceedsBudget(lines(4_000), lines(1))).toBe(true);
  });

  it("is past the budget over a million cells", () => {
    // (999 + 1) x (999 + 1) = 1,000,000 cells.
    expect(diffExceedsBudget(lines(999), lines(999))).toBe(false);
    // (1,000 + 1) x (999 + 1) = 1,001,000.
    expect(diffExceedsBudget(lines(1_000), lines(999))).toBe(true);
  });

  it("counts an empty document as one line", () => {
    // 3,999 + 1 (empty) lines is within; 4,000 + 1 (empty) is not.
    expect(diffExceedsBudget(lines(3_999), "")).toBe(false);
    expect(diffExceedsBudget(lines(4_000), "")).toBe(true);
  });
});
