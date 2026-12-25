import { useState, type MouseEvent } from "react";
import { CircleSlash } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../utils";
import {
  getTagActiveColor,
  getTagColor,
  UNTAGGED_FILTER,
} from "../lib/skillTags";
import { useRowOverflow } from "../hooks/useRowOverflow";

interface Props {
  /** Every tag present in the list being filtered, in display order. */
  tags: string[];
  selected: ReadonlySet<string>;
  onToggle: (tag: string) => void;
  /** Clears the tag filter: the "all tags" pill. */
  onClear: () => void;
  /** Whether any skill in the list carries no tags, which is what the untagged pill filters. */
  hasUntagged: boolean;
  /**
   * Right-click on a tag. Omitted where tag management is not offered (the
   * drawer that adds skills to an Agent or a project only filters).
   */
  onTagContextMenu?: (tag: string, event: MouseEvent) => void;
  /** Optional caption for a column layout. A single filter row reads fine without one. */
  label?: string;
  className?: string;
}

/**
 * The tag half of a skill filter bar. My Skills and the drawer that adds skills
 * to an Agent or a project render this, so a tag looks and behaves the same in
 * both: same order, same colours, same "all tags" and "untagged" pills.
 *
 * A library with fifty tags would otherwise push the list it filters off the
 * screen, so anything past the first row folds behind one control. "All tags"
 * and "untagged" never fold: they are what tells the user no tag filter is set.
 */
export function TagFilterPills({
  tags,
  selected,
  onToggle,
  onClear,
  hasUntagged,
  onTagContextMenu,
  label,
  className,
}: Props) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const { ref, height, firstFoldedIndex } = useRowOverflow(tags.join("\u0000"));
  const folded = firstFoldedIndex !== null && !expanded;
  const visibleTags = firstFoldedIndex === null ? tags : tags.slice(0, firstFoldedIndex);
  const foldedTags = firstFoldedIndex === null ? [] : tags.slice(firstFoldedIndex);
  // Tags the fold is hiding that still filter the list: the control has to say
  // so, or the user has no way to find them again.
  const selectedInFoldedRows = folded
    ? foldedTags.filter((tag) => selected.has(tag)).length
    : 0;

  const chip = (tag: string) => {
    const active = selected.has(tag);
    return (
      <button
        key={tag}
        type="button"
        data-foldable
        aria-pressed={active}
        onClick={() => onToggle(tag)}
        onContextMenu={
          onTagContextMenu
            ? (event) => {
                event.preventDefault();
                onTagContextMenu(tag, event);
              }
            : undefined
        }
        title={onTagContextMenu ? t("mySkills.tags.manageHint") : tag}
        className={cn(
          "max-w-full truncate rounded-full px-2.5 py-0.5 text-[12px] font-medium transition-colors",
          active ? getTagActiveColor(tag, tags) : getTagColor(tag, tags)
        )}
      >
        {tag}
      </button>
    );
  };

  const foldControl = (text: string, className?: string) => (
    <button
      type="button"
      aria-expanded={expanded}
      onClick={() => setExpanded((wasExpanded) => !wasExpanded)}
      className={cn(
        "shrink-0 whitespace-nowrap rounded-full px-2 py-0.5 text-[12px] font-medium tabular-nums text-muted transition-colors hover:bg-surface-hover hover:text-secondary",
        className
      )}
    >
      {text}
    </button>
  );

  return (
    <div className={cn("flex min-w-0 flex-1 items-start gap-1.5", className)}>
      <div className="flex shrink-0 items-center gap-1.5">
        {label && <span className="text-[12px] text-muted">{label}</span>}
        <button
          type="button"
          aria-pressed={selected.size === 0}
          onClick={onClear}
          className={cn(
            "rounded-full px-2.5 py-0.5 text-[12px] font-medium transition-colors",
            selected.size === 0
              ? "bg-accent text-white dark:bg-accent dark:text-white"
              : "bg-surface-hover text-muted hover:text-secondary"
          )}
        >
          {t("mySkills.tags.allTags")}
        </button>
        {hasUntagged && (
          <button
            type="button"
            aria-pressed={selected.has(UNTAGGED_FILTER)}
            onClick={() => onToggle(UNTAGGED_FILTER)}
            title={t("mySkills.tags.untagged")}
            className={cn(
              "inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[12px] font-medium transition-colors",
              selected.has(UNTAGGED_FILTER)
                ? "bg-surface-active text-primary"
                : "border border-dashed border-border text-muted hover:text-secondary"
            )}
          >
            <CircleSlash className="h-3 w-3" />
            {t("mySkills.tags.untagged")}
          </button>
        )}
      </div>

      <div
        ref={ref}
        style={folded && height > 0 ? { maxHeight: height } : undefined}
        className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 overflow-hidden"
      >
        {visibleTags.map(chip)}
        {/* Only the clipped tail is inert: the chips on the visible row must
            stay clickable and reachable; `display: contents` keeps them all in
            the same flex flow. */}
        {foldedTags.length > 0 && (
          <div className="contents" inert={folded}>
            {foldedTags.map(chip)}
          </div>
        )}
        {foldedTags.length > 0 && !folded && foldControl(t("mySkills.tags.showFewer"))}
      </div>

      {folded && foldControl(
        [
          t("mySkills.tags.more", { count: foldedTags.length }),
          selectedInFoldedRows > 0 && t("mySkills.tags.moreSelected", { count: selectedInFoldedRows }),
        ].filter(Boolean).join(" · "),
        selectedInFoldedRows > 0 ? "text-accent-light hover:text-accent-light" : undefined
      )}
    </div>
  );
}
