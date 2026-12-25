import type { ReactNode } from "react";
import { Check, ChevronDown, Layers, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../utils";
import { usePopover } from "../hooks/usePopover";
import type { PresetActions } from "../hooks/usePresetActions";
import { getPresetIconOption } from "../lib/presetIcons";

interface Props {
  actions: PresetActions;
  /** Shown above the presets, in place of the names of several agents. */
  header?: ReactNode;
}

const MENU_WIDTH = 340;
const MENU_MAX_HEIGHT = 480;

/** Button with a menu that adds presets to the agents of a page, or removes them. */
export function PresetMenu({ actions, header }: Props) {
  const { t } = useTranslation();
  const { agents, rows, busyId, covered, askAdd, askRemove } = actions;
  const { open, setOpen, containerRef, menuClassName, maxHeight } = usePopover({
    width: MENU_WIDTH,
    maxHeight: MENU_MAX_HEIGHT,
    covered,
  });

  if (rows.length === 0 && !header) return null;

  const statusText = ({ status, installed, total }: PresetActions["rows"][number]) => {
    if (status === "active") return t("presetActions.statusAll");
    if (status === "inactive") return t("presetActions.statusNone");
    if (agents.length === 1) return t("presetActions.statusSome", { installed, total });
    if (installed === 0) return t("presetActions.statusSomeAgents");
    return t("presetActions.statusEveryAgent", { installed, total, agents: agents.length });
  };

  return (
    <div ref={containerRef} className="relative shrink-0">
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        className={cn(
          "app-toolbar-button app-toolbar-button-secondary",
          open && "bg-surface-hover text-secondary"
        )}
      >
        {busyId ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Layers className="h-3.5 w-3.5" />}
        {t("presetActions.menu")}
        <ChevronDown className="h-3.5 w-3.5" />
      </button>

      {open && (
        <div
          className={cn(
            menuClassName,
            "overflow-y-auto rounded-lg border border-border bg-surface p-1.5 text-left shadow-lg"
          )}
          style={{ width: MENU_WIDTH, maxHeight }}
        >
          {(header || agents.length > 1) && (
            <div className="mb-1.5 border-b border-border-faint px-2 pb-2 pt-1 text-[12px] leading-relaxed text-muted">
              {header || t("presetActions.appliesTo", {
                agents: agents.map((agent) => agent.display_name).join(", "),
              })}
            </div>
          )}
          {rows.map((row) => {
            const { preset, status } = row;
            const { icon: Icon, colorClass } = getPresetIconOption(preset);
            return (
              <div
                key={preset.id}
                title={preset.description ?? undefined}
                className="flex items-center gap-2.5 rounded-md px-2 py-1.5 hover:bg-surface-hover"
              >
                {busyId === preset.id
                  ? <Loader2 className="h-4 w-4 shrink-0 animate-spin text-muted" />
                  : <Icon className={cn("h-4 w-4 shrink-0", colorClass)} />}
                <div className="min-w-0 flex-1">
                  <p className="truncate text-[13px] font-medium text-secondary">{preset.name}</p>
                  <p className="flex items-center gap-1 text-[12px] text-muted tabular-nums">
                    {status === "active" && <Check className="h-3 w-3 shrink-0 text-accent-light" />}
                    {statusText(row)}
                  </p>
                </div>
                {status !== "active" && (
                  <button
                    type="button"
                    disabled={busyId !== null}
                    onClick={() => askAdd(preset)}
                    aria-label={t("presetActions.addTitle", { name: preset.name })}
                    className="shrink-0 rounded-md px-2 py-1 text-[12px] font-medium text-accent-light outline-none transition-colors hover:bg-accent-bg focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
                  >
                    {t(status === "partial" ? "presetActions.addRest" : "presetActions.add")}
                  </button>
                )}
                {status !== "inactive" && (
                  <button
                    type="button"
                    disabled={busyId !== null}
                    onClick={() => askRemove(preset)}
                    aria-label={t("presetActions.removeTitle", { name: preset.name })}
                    className="shrink-0 rounded-md px-2 py-1 text-[12px] font-medium text-muted outline-none transition-colors hover:bg-surface-active hover:text-secondary focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
                  >
                    {t("presetActions.remove")}
                  </button>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
