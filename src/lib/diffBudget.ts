/** The view renders every changed row, so a pair is only compared within these
 * bounds (#658); a larger pair gets a one-line summary instead. Initial
 * engineering budgets, not measured limits.
 *
 * The `diff_documents` command checks the same bounds (`document_too_large`
 * in `src-tauri/src/core/document_diff/budget.rs`); the two must match, and
 * a test on each side pins the same numbers. The viewer checks here first so
 * a pair too large to render never crosses IPC. */
const MAX_DIFF_CELLS = 1_000_000;
const MAX_DIFF_LINES = 4_000;

export function diffExceedsBudget(original: string, updated: string): boolean {
  const left = original.split("\n").length;
  const right = updated.split("\n").length;
  return (left + 1) * (right + 1) > MAX_DIFF_CELLS || left + right > MAX_DIFF_LINES;
}
