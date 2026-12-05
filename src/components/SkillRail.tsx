import { useEffect, useRef } from "react";
import { ChevronDown, ChevronUp, PanelLeftClose, PanelLeftOpen, Search } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../utils";
import { DocumentFileList, type DocumentPanelFiles } from "./markdown/DocumentPanel";

export interface SkillRailItem {
  id: string;
  name: string;
}

interface SkillRailProps {
  /** Skills in library order, after the library's filters. */
  items: SkillRailItem[];
  /** The open skill. Listed first, apart from the others, when the filters hide it. */
  active: SkillRailItem;
  files: DocumentPanelFiles;
  search: string;
  onSearchChange: (value: string) => void;
  /** Set while any library filter or search hides skills. */
  filterSummary: { shown: number; total: number; onClear: () => void } | null;
  collapsed: boolean;
  onToggleCollapse: () => void;
  onSelect: (id: string) => void;
  onStep: (delta: -1 | 1) => void;
}

/** The library's skills beside the open one, which expands to its files. */
export function SkillRail({
  items,
  active,
  files,
  search,
  onSearchChange,
  filterSummary,
  collapsed,
  onToggleCollapse,
  onSelect,
  onStep,
}: SkillRailProps) {
  const { t } = useTranslation();
  const activeRef = useRef<HTMLButtonElement>(null);
  const activeListed = items.some((item) => item.id === active.id);

  useEffect(() => {
    activeRef.current?.scrollIntoView({ block: "nearest" });
  }, [active.id, collapsed]);

  const stripButton =
    "flex h-7 w-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary";

  if (collapsed) {
    return (
      <div
        data-rail-collapsed="true"
        className="flex w-10 shrink-0 flex-col items-center gap-1 border-r border-border-subtle bg-surface py-2.5"
      >
        <button
          type="button"
          onClick={onToggleCollapse}
          aria-expanded={false}
          aria-label={t("mySkills.rail.expand")}
          title={t("mySkills.rail.expand")}
          className={stripButton}
        >
          <PanelLeftOpen className="h-4 w-4" />
        </button>
        <span aria-hidden className="my-1 w-5 border-t border-border-faint" />
        <button
          type="button"
          onClick={() => onStep(-1)}
          aria-label={t("mySkills.rail.previous")}
          title={`${t("mySkills.rail.previous")} (K)`}
          className={stripButton}
        >
          <ChevronUp className="h-4 w-4" />
        </button>
        <button
          type="button"
          onClick={() => onStep(1)}
          aria-label={t("mySkills.rail.next")}
          title={`${t("mySkills.rail.next")} (J)`}
          className={stripButton}
        >
          <ChevronDown className="h-4 w-4" />
        </button>
      </div>
    );
  }

  const renderRow = (item: SkillRailItem) => {
    const isActive = item.id === active.id;
    return (
      <div key={item.id}>
        <button
          ref={isActive ? activeRef : undefined}
          type="button"
          onClick={() => onSelect(item.id)}
          aria-current={isActive ? "page" : undefined}
          title={item.name}
          className={cn(
            "flex w-full min-w-0 items-center rounded-md px-2 py-1.5 text-left text-[13px] transition-colors",
            isActive ? "bg-surface-active font-medium text-primary" : "text-secondary hover:bg-surface-hover"
          )}
        >
          <span className="min-w-0 flex-1 truncate">{item.name}</span>
        </button>
        {isActive && (
          <div className="mt-0.5 mb-1.5 ml-2.5 border-l border-border-faint pl-1.5">
            <DocumentFileList files={files} />
          </div>
        )}
      </div>
    );
  };

  return (
    <div data-rail-collapsed="false" className="flex w-full min-w-0 flex-col border-r border-border-subtle bg-surface">
      <div className="flex items-center gap-1.5 border-b border-border-faint px-2 py-2">
        <div className="relative min-w-0 flex-1">
          <Search className="absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted" />
          <input
            type="text"
            value={search}
            onChange={(e) => onSearchChange(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape" && search) {
                e.preventDefault();
                onSearchChange("");
              }
            }}
            placeholder={t("mySkills.rail.search")}
            aria-label={t("mySkills.rail.search")}
            className="app-input h-7 w-full py-0 pl-8 text-[12px]"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
          />
        </div>
        <button
          type="button"
          onClick={onToggleCollapse}
          aria-expanded={true}
          aria-label={t("mySkills.rail.collapse")}
          title={t("mySkills.rail.collapse")}
          className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
        >
          <PanelLeftClose className="h-3.5 w-3.5" />
        </button>
      </div>

      {filterSummary && (
        <div className="flex items-center justify-between gap-2 border-b border-border-faint px-3 py-1.5 text-[12px] text-muted">
          <span className="truncate">
            {t("mySkills.rail.filtered", { shown: filterSummary.shown, total: filterSummary.total })}
          </span>
          <button
            type="button"
            onClick={filterSummary.onClear}
            className="shrink-0 rounded-md px-1.5 py-0.5 text-secondary transition-colors hover:bg-surface-hover"
          >
            {t("mySkills.rail.clearFilters")}
          </button>
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto px-2 py-2 scrollbar-hide">
        {!activeListed && (
          <div className="mb-2 border-b border-border-faint pb-2">
            <div className="mb-1 px-2 text-[12px] text-muted">{t("mySkills.rail.outsideFilter")}</div>
            {renderRow(active)}
          </div>
        )}
        {items.length === 0 ? (
          <div className="px-2 py-1 text-[12px] text-muted">{t("mySkills.rail.empty")}</div>
        ) : (
          <div className="space-y-0.5">{items.map(renderRow)}</div>
        )}
      </div>
    </div>
  );
}
