import type { MouseEvent } from "react";
import { CircleSlash, Tag } from "lucide-react";
import { useTranslation } from "react-i18next";
import { UNTAGGED_FILTER } from "../lib/skillTags";
import { FilterMenu, FilterMenuEmpty, FilterMenuOption, FilterMenuSection } from "./FilterMenu";

/** Past this many tags the menu gets a search field. */
const SEARCHABLE_AT = 8;

interface Props {
  /** Every tag present in the list being filtered, in display order. */
  tags: string[];
  /** Skills carrying each tag, shown beside it. Optional. */
  counts?: ReadonlyMap<string, number>;
  selected: ReadonlySet<string>;
  onToggle: (tag: string) => void;
  onClear: () => void;
  /** Whether any skill in the list carries no tags, which is what the untagged row filters. */
  hasUntagged: boolean;
  /**
   * Right-click on a tag. Omitted where tag management is not offered (the
   * drawer that adds skills to an Agent or a project only filters).
   */
  onTagContextMenu?: (tag: string, event: MouseEvent) => void;
  className?: string;
}

/**
 * The Tags filter. My Skills and the drawer that adds skills to an Agent or a
 * project render this, so a tag filter looks and behaves the same in both. A
 * menu rather than pills: a library with fifty tags would otherwise push the
 * list it filters off the screen.
 */
export function TagFilterMenu({
  tags,
  counts,
  selected,
  onToggle,
  onClear,
  hasUntagged,
  onTagContextMenu,
  className,
}: Props) {
  const { t } = useTranslation();
  const untaggedLabel = t("mySkills.tags.untagged");

  return (
    <FilterMenu
      label={t("mySkills.tags.filter")}
      icon={Tag}
      count={selected.size}
      // A stale selection keeps the menu open so it can still be cleared.
      disabled={tags.length === 0 && !hasUntagged && selected.size === 0}
      onClear={onClear}
      clearLabel={t("mySkills.tags.clear")}
      searchable={tags.length > SEARCHABLE_AT}
      className={className}
    >
      {({ query, close }) => {
        const shownTags = query ? tags.filter((tag) => tag.toLowerCase().includes(query)) : tags;
        // An untagged row over a list with no untagged skill filters to nothing.
        const showUntagged = hasUntagged && (!query || untaggedLabel.toLowerCase().includes(query));

        if (!showUntagged && shownTags.length === 0) {
          return <FilterMenuEmpty>{t("mySkills.filterMenu.noMatches")}</FilterMenuEmpty>;
        }
        return (
          <>
            {showUntagged && (
              <FilterMenuSection>
                <FilterMenuOption
                  label={untaggedLabel}
                  icon={<CircleSlash className="h-3.5 w-3.5 shrink-0 text-muted" />}
                  checked={selected.has(UNTAGGED_FILTER)}
                  onToggle={() => onToggle(UNTAGGED_FILTER)}
                />
              </FilterMenuSection>
            )}
            {shownTags.length > 0 && (
              <FilterMenuSection>
                {shownTags.map((tag) => (
                  <FilterMenuOption
                    key={tag}
                    label={tag}
                    count={counts?.get(tag)}
                    checked={selected.has(tag)}
                    onToggle={() => onToggle(tag)}
                    title={onTagContextMenu ? `${tag} · ${t("mySkills.tags.manageHint")}` : tag}
                    onContextMenu={
                      onTagContextMenu
                        ? (event) => {
                            event.preventDefault();
                            // The rename/delete menu opens at page level; the
                            // filter menu's backdrop would sit over it.
                            close();
                            onTagContextMenu(tag, event);
                          }
                        : undefined
                    }
                  />
                ))}
              </FilterMenuSection>
            )}
          </>
        );
      }}
    </FilterMenu>
  );
}
