import { useTranslation } from "react-i18next";
import { X } from "lucide-react";
import { cn } from "../utils";

export interface ActiveFilter {
  /** Unique across every filter in the row, e.g. `tag:docs`. */
  key: string;
  label: string;
  onRemove: () => void;
}

interface Props {
  filters: ActiveFilter[];
  onClearAll: () => void;
  className?: string;
}

/**
 * The values the Source and Tags menus are filtering by, each removable on its
 * own. A menu hides what it holds once closed, so this row is what tells the
 * user why the list is shorter. Renders nothing while no filter is set.
 */
export function ActiveFilterChips({ filters, onClearAll, className }: Props) {
  const { t } = useTranslation();
  if (filters.length === 0) return null;

  return (
    <div className={cn("flex flex-wrap items-center gap-1.5", className)}>
      {filters.map((filter) => (
        <span
          key={filter.key}
          className="inline-flex max-w-[240px] items-center gap-0.5 rounded-md border border-border-subtle bg-surface py-0.5 pl-2 pr-0.5 text-[12px] font-medium text-secondary"
        >
          <span className="truncate" title={filter.label}>
            {filter.label}
          </span>
          <button
            type="button"
            onClick={filter.onRemove}
            aria-label={t("mySkills.activeFilters.remove", { label: filter.label })}
            className="shrink-0 rounded-md p-0.5 text-muted transition-colors hover:bg-surface-hover hover:text-primary"
          >
            <X className="h-3 w-3" />
          </button>
        </span>
      ))}
      <button
        type="button"
        onClick={onClearAll}
        className="rounded-md px-1.5 py-0.5 text-[12px] font-medium text-muted transition-colors hover:text-primary"
      >
        {t("mySkills.activeFilters.clearAll")}
      </button>
    </div>
  );
}
