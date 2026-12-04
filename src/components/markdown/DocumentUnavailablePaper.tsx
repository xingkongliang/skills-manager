import { FileQuestion, FileWarning } from "lucide-react";
import { useTranslation } from "react-i18next";
import { DetailEmptyPaper } from "../DetailPaper";
import type { DocumentLoadFailure } from "./documentLoadFailure";

export function DocumentUnavailablePaper({ failure }: { failure?: DocumentLoadFailure | null }) {
  const { t } = useTranslation();
  return failure === "too_large" ? (
    <DetailEmptyPaper icon={FileWarning} text={t("markdown.tooLarge")} />
  ) : (
    <DetailEmptyPaper icon={FileQuestion} text={t("common.documentMissing")} />
  );
}
