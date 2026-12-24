import type { TFunction } from "i18next";
import { toast } from "sonner";

/** Name the updated skills that still have an old, edited copy in an agent folder. */
export function warnKeptCopies(t: TFunction, skillNames: string[]) {
  if (skillNames.length === 0) return;
  toast.warning(t("mySkills.keptCopies", { names: skillNames.slice(0, 3).join("、") }));
}
