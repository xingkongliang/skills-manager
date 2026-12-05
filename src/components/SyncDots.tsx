import { useState } from "react";
import { ChevronUp } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ManagedSkill, ToolInfo } from "../lib/tauri";
import { cn } from "../utils";
import { AgentIcon } from "./AgentIcon";
import { hasAgentIcon } from "../lib/agentIcons";
import { agentToggleState } from "../lib/agentToggleState";

function shortLabel(displayName: string, key: string): string {
  const words = displayName.trim().split(/\s+/).filter(Boolean);
  if (words.length >= 2) {
    return (words[0][0] + words[1][0]).toUpperCase();
  }
  const word = words[0] || key;
  return word.slice(0, 2).toUpperCase();
}

type DotState = "synced" | "available" | "orphan" | "chosen" | "pending" | "excluded";

interface Dot {
  key: string;
  displayName: string;
  state: DotState;
}

interface Props {
  skill: ManagedSkill;
  tools: ToolInfo[];
  limit?: number;
  size?: "sm" | "md";
  className?: string;
  /**
   * When true, also surface skill targets whose agent is no longer installed/enabled
   * (e.g. CLI uninstalled or disabled in Settings) so the indicator does not silently
   * disappear while the store still treats the skill as synced.
   */
  includeOrphan?: boolean;
  /**
   * When provided, each agent dot becomes a button: clicking syncs/unsyncs the
   * skill from that agent. The handler receives the next desired state.
   */
  onToggle?: (toolKey: string, enabled: boolean) => void;
  /**
   * Preset mode: the dots show the viewed preset's agent choices for this
   * skill, and `onToggle` edits a choice. `enabledTools` is null when the
   * skill is not in the preset; its dots are then dimmed and inert.
   */
  presetChoice?: {
    enabledTools: ReadonlySet<string> | null;
    /** Only the active preset deploys, so only there is "chosen" pending. */
    showPendingSync: boolean;
  };
}

function presetDotState(
  key: string,
  deployed: boolean,
  presetChoice: NonNullable<Props["presetChoice"]>
): DotState {
  if (!presetChoice.enabledTools) return "excluded";
  const state = agentToggleState(
    { enabled: presetChoice.enabledTools.has(key), deployed },
    presetChoice.showPendingSync
  );
  if (state === "deployed") return "synced";
  if (state === "pending") return "pending";
  if (state === "enabled") return "chosen";
  return "available";
}

export function SyncDots({
  skill,
  tools,
  limit,
  size = "md",
  className,
  includeOrphan = false,
  onToggle,
  presetChoice,
}: Props) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const syncedKeys = new Set(skill.targets.map((t) => t.tool));
  const activeTools = tools.filter((t) => t.installed && t.enabled);
  const activeKeys = new Set(activeTools.map((t) => t.key));

  const dots: Dot[] = activeTools.map((tool) => ({
    key: tool.key,
    displayName: tool.display_name,
    state: presetChoice
      ? presetDotState(tool.key, syncedKeys.has(tool.key), presetChoice)
      : syncedKeys.has(tool.key) ? "synced" : "available",
  }));

  if (includeOrphan) {
    for (const target of skill.targets) {
      if (activeKeys.has(target.tool)) continue;
      const known = tools.find((t) => t.key === target.tool);
      dots.push({
        key: target.tool,
        displayName: known?.display_name || target.tool,
        state: "orphan",
      });
    }
  }

  const collapsedDots = typeof limit === "number" ? dots.slice(0, limit) : dots;
  const hiddenCount = dots.length - collapsedDots.length;
  const visible = onToggle && expanded ? dots : collapsedDots;

  const dim = size === "sm"
    ? "h-[16px] w-[16px] text-[8px]"
    : "h-[18px] w-[18px] text-[9px]";

  const iconStateClass: Record<DotState, string> = {
    synced: "bg-surface",
    chosen: "bg-surface",
    pending: "ring-1 ring-inset ring-amber-500/60 bg-surface",
    available: "bg-surface opacity-45",
    excluded: "bg-surface opacity-20",
    orphan: "ring-1 ring-inset ring-amber-500/60 bg-surface",
  };

  const textStateClass: Record<DotState, string> = {
    synced: "border-transparent bg-[var(--color-text-primary)] text-[var(--color-bg)]",
    chosen: "border-transparent bg-[var(--color-text-primary)] text-[var(--color-bg)]",
    pending: "border border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400",
    available: "border border-border-subtle bg-surface-hover text-faint",
    excluded: "border border-border-subtle bg-surface-hover text-faint opacity-50",
    orphan: "border border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400",
  };

  const stateTitle: Record<DotState, string> = presetChoice
    ? {
        synced: ` · ${t("mySkills.agentDot.deployed")}`,
        chosen: ` · ${t("mySkills.agentDot.chosen")}`,
        pending: ` · ${t("mySkills.agentDot.pending")}`,
        available: ` · ${t("mySkills.agentDot.off")}`,
        excluded: ` · ${t("mySkills.agentDot.notInPreset")}`,
        orphan: "",
      }
    : {
        synced: " · synced",
        chosen: "",
        pending: "",
        available: "",
        excluded: "",
        orphan: " · synced · agent unavailable",
      };

  const clickHint: Record<DotState, string> = presetChoice
    ? {
        synced: ` · ${t("mySkills.agentDot.clickOff")}`,
        chosen: ` · ${t("mySkills.agentDot.clickOff")}`,
        pending: ` · ${t("mySkills.agentDot.clickOff")}`,
        available: ` · ${t("mySkills.agentDot.clickOn")}`,
        excluded: "",
        orphan: "",
      }
    : {
        synced: ` · ${t("mySkills.targetClickUninstall")}`,
        chosen: "",
        pending: "",
        available: ` · ${t("mySkills.targetClickInstall")}`,
        excluded: "",
        orphan: ` · ${t("mySkills.targetClickUninstall")}`,
      };

  return (
    <div className={cn("flex items-center gap-[2px]", onToggle && expanded && "max-w-[160px] flex-wrap", className)}>
      {visible.map((dot) => {
        const useIcon = hasAgentIcon(dot.key);
        const clickable = !!onToggle && dot.state !== "excluded";
        const title = `${dot.displayName}${stateTitle[dot.state]}${clickable ? clickHint[dot.state] : ""}`;
        const baseClass = cn(
          "inline-flex shrink-0 select-none items-center justify-center overflow-hidden rounded-[4px] transition-colors",
          dim,
          useIcon ? iconStateClass[dot.state] : cn("border font-mono font-medium tracking-tight", textStateClass[dot.state]),
          clickable && "cursor-pointer hover:ring-1 hover:ring-border-strong focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent",
        );
        const content = useIcon ? (
          <AgentIcon
            agentKey={dot.key}
            className="h-full w-full rounded-[4px] border-0 bg-transparent"
          />
        ) : (
          shortLabel(dot.displayName, dot.key)
        );

        if (clickable) {
          return (
            <button
              type="button"
              key={dot.key}
              title={title}
              aria-label={title}
              onClick={(e) => {
                e.preventDefault();
                e.stopPropagation();
                onToggle?.(dot.key, dot.state === "available");
              }}
              className={baseClass}
            >
              {content}
            </button>
          );
        }

        return (
          <span key={dot.key} title={title} className={baseClass}>
            {content}
          </span>
        );
      })}
      {hiddenCount > 0 && (onToggle ? (
        <button
          type="button"
          title={t(expanded ? "common.collapse" : "common.expandAll")}
          aria-label={t(expanded ? "common.collapse" : "common.expandAll")}
          aria-expanded={expanded}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            setExpanded((value) => !value);
          }}
          className={cn(
            "inline-flex shrink-0 select-none items-center justify-center rounded-[4px] border border-border-subtle bg-surface-hover font-mono font-medium text-faint hover:ring-1 hover:ring-border-strong focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent",
            dim,
          )}
        >
          {expanded ? <ChevronUp className="h-3 w-3" /> : `+${hiddenCount}`}
        </button>
      ) : (
        <span
          title={`+${hiddenCount} more agents`}
          className={cn(
            "inline-flex shrink-0 select-none items-center justify-center rounded-[4px] border border-border-subtle bg-surface-hover font-mono font-medium text-faint",
            dim,
          )}
        >
          +{hiddenCount}
        </span>
      ))}
    </div>
  );
}
