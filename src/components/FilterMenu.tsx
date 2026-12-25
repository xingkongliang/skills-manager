import { useMemo } from "react";
import { ListFilter, Square, SquareCheck, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { usePopover } from "../hooks/usePopover";
import { channelCandidates, channelLabel } from "../lib/skillChannels";
import { sourceCandidates } from "../lib/skillSource";
import type { ManagedSkill } from "../lib/tauri";
import { cn } from "../utils";

interface Props {
  /**
   * The whole list, before any filter: the menu must not change shape under the
   * pointer, nor lose a row that is still checked.
   */
  skills: ManagedSkill[];
  channels: ReadonlySet<string>;
  sources: ReadonlySet<string>;
  onChange: (channels: Set<string>, sources: Set<string>) => void;
  /** The edge of the button the menu lines up with. */
  align?: "left" | "right";
}

const toggled = (set: ReadonlySet<string>, key: string) => {
  const next = new Set(set);
  if (!next.delete(key)) next.add(key);
  return next;
};

/**
 * Filters by how a skill was installed and by where it comes from. The library
 * and the drawer that adds skills to an agent or a project both use this, so
 * they filter the same way.
 */
export function FilterMenu({ skills, channels, sources, onChange, align = "left" }: Props) {
  const { t } = useTranslation();
  const { open, setOpen, containerRef, menuClassName, maxHeight } = usePopover({ width: 256, maxHeight: 420, align });
  const channelRows = useMemo(
    () => channelCandidates(skills).map((row) => ({ ...row, label: channelLabel(t, row.key) })),
    [skills, t]
  );
  const sourceRows = useMemo(
    () => sourceCandidates(skills).map((row) => ({ ...row, label: row.label || t("mySkills.filterMenu.unknownSource") })),
    [skills, t]
  );
  const count = channels.size + sources.size;

  const section = (
    title: string,
    rows: { key: string; label: string; count: number }[],
    selected: ReadonlySet<string>,
    onToggle: (key: string) => void
  ) => (
    <div role="group" aria-label={title}>
      <div className="px-3 pb-1 pt-2 text-[12px] font-semibold text-muted">{title}</div>
      {rows.map(({ key, label, count: skillCount }) => {
        const checked = selected.has(key);
        const Box = checked ? SquareCheck : Square;
        return (
          <button
            key={key}
            type="button"
            aria-pressed={checked}
            onClick={() => onToggle(key)}
            className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[13px] text-secondary hover:bg-surface-hover"
            title={label}
          >
            <Box className={cn("h-3.5 w-3.5 shrink-0", checked ? "text-accent" : "text-faint")} />
            <span className="min-w-0 flex-1 truncate">{label}</span>
            <span className="shrink-0 text-[12px] tabular-nums text-faint">{skillCount}</span>
          </button>
        );
      })}
    </div>
  );

  return (
    <div ref={containerRef} className="relative shrink-0">
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        aria-haspopup="true"
        disabled={skills.length === 0}
        className={cn(
          "app-toolbar-button app-toolbar-button-secondary tabular-nums disabled:opacity-40",
          count > 0 && "border-accent-border bg-accent-bg text-accent-light hover:bg-accent-bg hover:text-accent-light"
        )}
      >
        <ListFilter className="h-3.5 w-3.5" />
        {t("mySkills.filterMenu.label")}
        {count > 0 && ` ${count}`}
      </button>
      {open && (
        // overscroll-contain stops a wheel that reaches the end of the list
        // from scrolling the page underneath it.
        <div
          className={cn(menuClassName, "w-64 overflow-y-auto overscroll-contain rounded-lg border border-border bg-surface pb-1 shadow-lg")}
          style={{ maxHeight }}
        >
          {count > 0 && (
            <button
              type="button"
              onClick={() => onChange(new Set(), new Set())}
              className="flex w-full items-center gap-2 border-b border-border-faint px-3 py-2 text-left text-[13px] text-muted hover:bg-surface-hover hover:text-secondary"
            >
              <X className="h-3.5 w-3.5" />
              {t("mySkills.filterMenu.clear")}
            </button>
          )}
          {section(t("mySkills.filterMenu.channel"), channelRows, channels, (key) =>
            onChange(toggled(channels, key), new Set(sources)))}
          {section(t("mySkills.filterMenu.source"), sourceRows, sources, (key) =>
            onChange(new Set(channels), toggled(sources, key)))}
        </div>
      )}
    </div>
  );
}
