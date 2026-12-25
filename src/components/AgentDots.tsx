import { Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { usePopover } from "../hooks/usePopover";
import { cn } from "../utils";
import { AgentIcon } from "./AgentIcon";
import { AgentToggleRow } from "./AgentToggleSection";

export interface AgentDot {
  key: string;
  displayName: string;
  deployed: boolean;
  /** It has the skill, but is no longer installed or enabled. */
  unavailable?: boolean;
}

interface Props {
  agents: AgentDot[];
  /** How many icons fit; the rest are counted. */
  limit?: number;
  size?: "sm" | "md";
  className?: string;
  /** Adds a button that opens a switch per agent. */
  onToggle?: (agentKey: string, enabled: boolean) => void;
  /** The agent being switched right now. */
  pendingKey?: string | null;
  /** A dialog asked by a switch is open on top of the menu. */
  covered?: boolean;
  /** Lets the host lift the whole card above its siblings while the menu is open. */
  onOpenChange?: (open: boolean) => void;
}

const MENU_WIDTH = 220;
const MENU_MAX_HEIGHT = 292;

/** Tells agents without an icon apart, which are custom ones. */
function initials(name: string): string {
  const words = name.trim().split(/\s+/);
  return (words.length > 1 ? words[0][0] + words[1][0] : name.slice(0, 2)).toUpperCase();
}

/** The agents that have a skill, as icons, and a menu that changes them. */
export function AgentDots({
  agents,
  limit = agents.length,
  size = "md",
  className,
  onToggle,
  pendingKey,
  covered,
  onOpenChange,
}: Props) {
  const { t } = useTranslation();
  const { open, setOpen, containerRef, menuClassName, maxHeight } = usePopover({
    onOpenChange,
    covered,
    width: MENU_WIDTH,
    maxHeight: MENU_MAX_HEIGHT,
  });

  if (agents.length === 0) return null;

  const deployed = agents.filter((agent) => agent.deployed);
  const shown = deployed.slice(0, limit);
  const rest = deployed.slice(limit).map((agent) => agent.displayName).join(", ");
  const restCount = deployed.length - shown.length;
  const cell = size === "sm" ? "h-[16px] min-w-[16px]" : "h-[18px] min-w-[18px]";
  const count = <span className="px-0.5 text-[11px] font-medium leading-none tabular-nums">+{restCount}</span>;

  return (
    <div ref={containerRef} className={cn("relative flex items-center gap-[2px]", className)}>
      {shown.map(({ key, displayName, unavailable }) => (
        <span
          key={key}
          title={unavailable ? `${displayName} · ${t("common.agentUnavailable")}` : displayName}
          className={cn(
            "inline-flex shrink-0 rounded-[4px]",
            unavailable && "ring-1 ring-inset ring-amber-500/60"
          )}
        >
          <AgentIcon
            agentKey={key}
            className={cn("rounded-[4px] border-0", cell, size === "sm" ? "w-[16px]" : "w-[18px]")}
            fallback={<span className="text-[8px] font-semibold text-secondary">{initials(displayName)}</span>}
          />
        </span>
      ))}
      {onToggle ? (
        <button
          type="button"
          title={rest || t("agentDots.choose")}
          aria-label={t("agentDots.choose")}
          aria-expanded={open}
          onClick={(e) => {
            e.stopPropagation();
            setOpen(!open);
          }}
          className={cn(
            "inline-flex shrink-0 items-center justify-center rounded-[4px] text-muted outline-none transition-colors hover:bg-surface-hover hover:text-secondary focus-visible:ring-2 focus-visible:ring-accent",
            cell,
            deployed.length === 0 && "gap-1 px-1 text-[12px]",
            open && "bg-surface-hover text-secondary"
          )}
        >
          {restCount > 0 ? count : <Plus className="h-3 w-3" />}
          {deployed.length === 0 && t("agentDots.add")}
        </button>
      ) : restCount > 0 && (
        <span title={rest} className={cn("inline-flex shrink-0 items-center text-muted", cell)}>{count}</span>
      )}
      {open && onToggle && (
        <div
          className={cn(
            menuClassName,
            "cursor-default overflow-y-auto rounded-lg border border-border bg-surface px-3.5 py-1.5 shadow-lg"
          )}
          style={{ width: MENU_WIDTH, maxHeight }}
          onClick={(e) => e.stopPropagation()}
        >
          {agents.map((agent) => (
            <AgentToggleRow
              key={agent.key}
              item={{
                ...agent,
                isAvailable: !agent.unavailable,
                badgeLabel: agent.unavailable ? t("mySkills.agentToggleUnavailable") : null,
              }}
              loading={pendingKey === agent.key}
              onToggle={onToggle}
            />
          ))}
        </div>
      )}
    </div>
  );
}
