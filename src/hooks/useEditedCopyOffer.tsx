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

/**
 * Taking one skill away from an agent stops when the agent's copy holds
 * content the library lacks. `attempt` runs `remove(false)` and then `done`;
 * if the removal stops that way, it offers to delete the copy anyway, and on
 * confirmation runs `remove(true)` and then `done`. Other errors are thrown.
 * Render `dialog`.
 */
export function useEditedCopyOffer() {
  const { t } = useTranslation();
  const [offer, setOffer] = useState<{
    paths: string[];
    deleteAnyway: () => Promise<void>;
  } | null>(null);

  const attempt = useCallback(async (
    remove: (force: boolean) => Promise<void>,
    done: () => Promise<void>
  ) => {
    try {
      await remove(false);
    } catch (error) {
      const paths = editedCopyPaths(error);
      if (!paths) throw error;
      setOffer({
        paths,
        deleteAnyway: async () => {
          await remove(true);
          await done();
        },
      });
      return;
    }
    await done();
  }, []);

  const dialog = (
    <ConfirmDialog
      open={offer !== null}
      title={t("editedCopy.title")}
      message={t("editedCopy.message")}
      details={offer?.paths}
      confirmLabel={t("editedCopy.confirm")}
      onClose={() => setOffer(null)}
      onConfirm={async () => {
        if (!offer) return;
        try {
          await offer.deleteAnyway();
        } catch (error) {
          toast.error(getErrorMessage(error, t("common.error")));
        }
      }}
    />
  );

  return { attempt, dialog };
}
