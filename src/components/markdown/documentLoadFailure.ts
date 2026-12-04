import { getErrorKind } from "../../lib/error";

export type DocumentLoadFailure = "too_large" | "missing";

export function documentLoadFailure(error: unknown): DocumentLoadFailure {
  return getErrorKind(error) === "too_large" ? "too_large" : "missing";
}
