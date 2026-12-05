import { FileQuestion, FileWarning } from "lucide-react";
import { useTranslation } from "react-i18next";
import { DetailEmptyState } from "../DetailEmptyState";
import type { DocumentLoadFailure } from "./documentLoadFailure";

export function DocumentUnavailableState({ failure }: { failure?: DocumentLoadFailure | null }) {
  const { t } = useTranslation();
  return failure === "too_large" ? (
    <DetailEmptyState icon={FileWarning} text={t("markdown.tooLarge")} />
  ) : (
    <DetailEmptyState icon={FileQuestion} text={t("common.documentMissing")} />
  );
}
