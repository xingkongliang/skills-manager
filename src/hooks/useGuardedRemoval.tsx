import { useCallback, useState } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { getErrorMessage, isAppError } from "../lib/error";

/** The agent copies an undeploy refused because they hold content the library
 *  lacks, or `null` for any other error. An undeploy has no other conflict. */
export function editedCopyPaths(error: unknown): string[] | null {
  if (!isAppError(error) || error.kind !== "target_conflict") return null;
  return error.details?.conflicts.map((conflict) => conflict.path) ?? null;
}

/** Why one removal of a batch failed. A batch does not offer to delete an
 *  edited copy; it says it kept it, in the user's language. */
export function undeployFailureMessage(error: unknown, t: TFunction): string {
  const paths = editedCopyPaths(error);
  if (paths) return t("editedCopy.kept", { path: paths[0] });
  return getErrorMessage(error, t("common.error"));
}

type Question = { proceed: () => Promise<void> } & (
  | { kind: "shared"; agents: string[] }
  | { kind: "edited"; paths: string[] }
);

/**
 * Taking a skill away from an agent, and asking first when that takes more than
 * the user may expect. `attempt` runs `remove(false)` and then `done`, but:
 *
 * - `alsoReadBy` names agents that read the same folder (`lib/sharedFolders`).
 *   When there are any, it starts only once the user agrees.
 * - When the agent's copy holds content the library lacks, the removal stops.
 *   It then offers to delete the copy anyway, with `remove(true)`.
 *
 * Other errors are thrown, or shown when a question was asked. Render `dialog`.
 */
export function useGuardedRemoval() {
  const { t } = useTranslation();
  const [question, setQuestion] = useState<Question | null>(null);

  const attempt = useCallback(async (
    remove: (force: boolean) => Promise<void>,
    done: () => Promise<void>,
    alsoReadBy: string[]
  ) => {
    const run = async () => {
      try {
        await remove(false);
      } catch (error) {
        const paths = editedCopyPaths(error);
        if (!paths) throw error;
        setQuestion({
          kind: "edited",
          paths,
          proceed: async () => {
            await remove(true);
            await done();
          },
        });
        return;
      }
      await done();
    };
    if (alsoReadBy.length > 0) setQuestion({ kind: "shared", agents: alsoReadBy, proceed: run });
    else await run();
  }, []);

  const dialog = question && (
    <ConfirmDialog
      open
      title={t(question.kind === "shared" ? "sharedFolder.title" : "editedCopy.title")}
      message={
        question.kind === "shared"
          ? t("sharedFolder.message", { agents: question.agents.join(", ") })
          : t("editedCopy.message")
      }
      details={question.kind === "edited" ? question.paths : undefined}
      confirmLabel={t(question.kind === "shared" ? "sharedFolder.confirm" : "editedCopy.confirm")}
      // Going on may ask the next question, which must stay.
      onClose={() => setQuestion((current) => (current === question ? null : current))}
      onConfirm={async () => {
        try {
          await question.proceed();
        } catch (error) {
          toast.error(getErrorMessage(error, t("common.error")));
        }
      }}
    />
  );

  return { attempt, dialog };
}
