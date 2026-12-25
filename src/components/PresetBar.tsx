import type { ComponentProps, ReactNode } from "react";
import { Check, ChevronDown, Loader2, Minus, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../utils";
import { usePopover } from "../hooks/usePopover";
import type { PresetActions } from "../hooks/usePresetActions";
import { getPresetIconOption } from "../lib/presetIcons";
import { presetStatusText } from "../lib/presetStatus";
import { MenuItem } from "./CardActionMenu";
import { PresetAgentPicker } from "./PresetAgentPicker";

interface Props {
  actions: PresetActions;
  /** For a page with several agents: which of them the presets are for. */
  agentPicker?: ComponentProps<typeof PresetAgentPicker>;
}

/**
 * The presets of a page in a row, each with how much of it is there. A click
 * only opens a menu; these must not look like the filter pills below them.
 */
export function PresetBar({ actions, agentPicker }: Props) {
  const { t } = useTranslation();
  const { rows } = actions;

  if (rows.length === 0 && !agentPicker) return null;

  // Presets go to those picked that are still in use. With none left it says
  // whom the choice was for: it must not read as "all of them".
  const inUse = agentPicker?.agents.filter(({ key }) => agentPicker.selected.includes(key)) ?? [];
  const picked = inUse.length > 0 ? inUse.map((agent) => agent.display_name) : agentPicker?.selected;

  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <span className="mr-0.5 text-[12px] text-muted">
        {t(agentPicker ? "project.presetAgents" : "sidebar.presets")}
      </span>
      {agentPicker && (
        <BarMenu
          width={300}
          maxHeight={320}
          trigger={
            <span className="max-w-[200px] truncate">
              {picked?.join(", ") || t("globalWorkspace.allAgents")}
            </span>
          }
        >
          {() => <PresetAgentPicker {...agentPicker} />}
        </BarMenu>
      )}
      {agentPicker && rows.length > 0 && <span aria-hidden="true" className="mx-1 h-5 w-px bg-border-subtle" />}
      {rows.map((row) => <PresetChip key={row.preset.id} row={row} actions={actions} />)}
    </div>
  );
}

function PresetChip({ row, actions }: { row: PresetActions["rows"][number]; actions: PresetActions }) {
  const { t } = useTranslation();
  const { agents, busyId, askAdd, askRemove } = actions;
  const { preset, status, installed, total } = row;
  const { icon: Icon, colorClass } = getPresetIconOption(preset);

  return (
    <BarMenu
      width={200}
      title={preset.description ?? undefined}
      trigger={
        <>
          {busyId === preset.id
            ? <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
            : <Icon className={cn("h-3.5 w-3.5 shrink-0", colorClass)} />}
          <span className="max-w-[140px] truncate text-secondary">{preset.name}</span>
          <span className="inline-flex items-center gap-0.5 text-[12px] font-normal tabular-nums">
            {status === "active" && <Check className="h-3 w-3 text-accent-light" />}
            {status === "partial"
              // Of several agents each may have other skills: the menu says more.
              ? agents.length === 1 ? `${installed}/${total}` : t("presetActions.statusPart")
              : t(status === "active" ? "presetActions.statusAll" : "presetActions.statusNone")}
          </span>
        </>
      }
    >
      {(close) => (
        <>
          <p className="px-2 pb-1.5 pt-1 text-[12px] text-muted tabular-nums">
            {presetStatusText(t, row, agents.length)}
          </p>
          {status !== "active" && (
            <MenuItem
              label={t(status === "partial" ? "presetActions.addRest" : "presetActions.add")}
              icon={<Plus className="h-3.5 w-3.5" />}
              disabled={busyId !== null}
              onSelect={() => { close(); askAdd(preset); }}
            />
          )}
          {status !== "inactive" && (
            <MenuItem
              label={t("presetActions.remove")}
              icon={<Minus className="h-3.5 w-3.5" />}
              disabled={busyId !== null}
              onSelect={() => { close(); askRemove(preset); }}
            />
          )}
        </>
      )}
    </BarMenu>
  );
}

function BarMenu({ trigger, title, width, maxHeight = 160, children }: {
  trigger: ReactNode;
  title?: string;
  width: number;
  maxHeight?: number;
  children: (close: () => void) => ReactNode;
}) {
  const { open, setOpen, containerRef, menuClassName, maxHeight: room } = usePopover({ width, maxHeight, align: "left" });
  return (
    <div
      ref={containerRef}
      className="relative"
      // Tabbing on to the next one: their menus would cover each other.
      onBlur={(e) => {
        if (open && e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) setOpen(false);
      }}
    >
      <button
        type="button"
        title={title}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className={cn("app-toolbar-button app-toolbar-button-secondary h-[34px] focus-visible:ring-2 focus-visible:ring-accent", open && "bg-surface-hover text-secondary")}
      >
        {trigger}
        <ChevronDown className="h-3 w-3 shrink-0" />
      </button>
      {open && (
        <div
          className={cn(menuClassName, "overflow-y-auto rounded-lg border border-border bg-surface p-1 shadow-lg")}
          style={{ width, maxHeight: room }}
        >
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}
