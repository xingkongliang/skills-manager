import { ArrowUpRight, Github, Globe } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { getErrorMessage } from "../lib/error";
import { openUrl } from "../lib/openUrl";
import type { SkillSourceLinks as Links } from "../lib/skillSource";

const linkClass =
  "group/link inline-flex min-w-0 max-w-full items-center gap-1.5 rounded-md px-1.5 py-0.5 text-muted transition-colors outline-none hover:bg-surface-hover hover:text-secondary focus-visible:ring-2 focus-visible:ring-accent";
const arrow = <ArrowUpRight className="h-3 w-3 shrink-0 text-faint group-hover/link:text-accent-light" />;

/** Where a skill comes from, for a detail sheet's meta row. */
export function SkillSourceLinks({ links: { primary, listingHref } }: { links: Links }) {
  const { t } = useTranslation();
  const open = (url: string) => {
    openUrl(url).catch((error: unknown) => {
      toast.error(getErrorMessage(error, t("common.error")));
    });
  };
  const Icon = primary.provider === "GitHub" ? Github : Globe;

  return (
    // Pulled left by the links' own padding, so the icon lines up with the text above.
    <div className="-ml-1.5 flex min-w-0 flex-wrap items-center gap-x-1 text-[12px]">
      <button type="button" onClick={() => open(primary.href)} title={primary.href} className={linkClass}>
        <Icon className="h-3.5 w-3.5 shrink-0" />
        <span className="shrink-0 font-medium text-secondary">{primary.provider}</span>
        <span className="truncate">{primary.label}</span>
        {primary.path && <span className="truncate font-mono">{primary.path}</span>}
        {arrow}
      </button>
      {listingHref && (
        <button type="button" onClick={() => open(listingHref)} title={listingHref} className={linkClass}>
          {t("mySkills.detail.viaSkillsSh")}
          {arrow}
        </button>
      )}
    </div>
  );
}

/** Between the source links and what shares their row. */
export const MetaDivider = () => <span aria-hidden="true" className="h-3.5 w-px shrink-0 bg-border" />;
