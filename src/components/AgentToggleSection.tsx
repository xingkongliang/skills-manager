import { useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../utils";
import { AgentIcon } from "./AgentIcon";
import { ToggleSwitch } from "./ToggleSwitch";

export interface AgentToggleItem {
  key: string;
  displayName: string;
  /** The skill is deployed to this agent. The switch deploys or undeploys it. */
  deployed: boolean;
  isAvailable: boolean;
  disabled?: boolean;
  badgeLabel?: string | null;
}

interface Props {
  items: AgentToggleItem[];
  togglingKey?: string | null;
  onToggle: (key: string, enabled: boolean) => void;
  className?: string;
}

/**
 * Agent rows for a detail sheet's side column, shared by the library and the
 * project page: one per agent, deployed or not, with a switch that changes it.
 */
export function AgentToggleSection({
  items,
  togglingKey,
  onToggle,
  className,
}: Props) {
  const { t } = useTranslation();
  const [showUnavailable, setShowUnavailable] = useState(false);

  const availableItems = items.filter((item) => item.isAvailable);
  const unavailableItems = items.filter((item) => !item.isAvailable);
  const syncedAvailableCount = availableItems.filter((item) => item.deployed).length;

  return (
    <div className={className}>
      <div className="mt-1 text-[12px] text-muted tabular-nums">
        {t("mySkills.syncSummary", {
          synced: syncedAvailableCount,
          total: availableItems.length,
        })}
      </div>

      {availableItems.length > 0 && (
        <div className="mt-2">
          {availableItems.map((item) => (
            <AgentToggleRow
              key={item.key}
              item={item}
              loading={togglingKey === item.key}
              onToggle={onToggle}
            />
          ))}
        </div>
      )}

      {unavailableItems.length > 0 && (
        <div className="mt-1.5">
          <button
            type="button"
            onClick={() => setShowUnavailable((prev) => !prev)}
            aria-expanded={showUnavailable}
            className="inline-flex items-center gap-1 text-[12px] text-muted transition-colors hover:text-secondary"
          >
            {showUnavailable ? <ChevronDown className="h-3 w-3" /> : <ChevronRight className="h-3 w-3" />}
            <span>{t("mySkills.agentUnavailableCount", { count: unavailableItems.length })}</span>
          </button>
          {showUnavailable && (
            <div className="mt-1">
              {unavailableItems.map((item) => (
                <AgentToggleRow
                  key={item.key}
                  item={item}
                  loading={togglingKey === item.key}
                  onToggle={onToggle}
                />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

export function AgentToggleRow({
  item,
  loading,
  onToggle,
}: {
  item: AgentToggleItem;
  loading: boolean;
  onToggle: (key: string, enabled: boolean) => void;
}) {
  return (
    <div
      className={cn(
        "-mx-2 flex h-8 min-w-0 items-center gap-2 rounded-md px-2 transition-colors",
        !item.disabled && "hover:bg-surface-hover"
      )}
      data-state={item.deployed ? "deployed" : "off"}
    >
      <span
        className={cn(
          "h-2 w-2 shrink-0 rounded-full",
          item.deployed ? "bg-accent-light" : "bg-surface-active"
        )}
      />
      <AgentIcon
        agentKey={item.key}
        displayName={item.displayName}
        className={cn("h-[18px] w-[18px] shrink-0 rounded-[4px]", item.disabled && "opacity-55")}
      />
      <span
        className={cn(
          "min-w-0 flex-1 truncate text-[13px]",
          item.disabled ? "text-muted" : "text-secondary"
        )}
        title={item.displayName}
      >
        {item.displayName}
      </span>
      {item.badgeLabel ? (
        <span className="shrink-0 rounded-full bg-surface-hover px-1.5 py-0.5 text-[11px] text-muted">
          {item.badgeLabel}
        </span>
      ) : null}
      <ToggleSwitch
        checked={item.deployed}
        disabled={item.disabled}
        loading={loading}
        onChange={() => onToggle(item.key, !item.deployed)}
        title={item.displayName}
      />
    </div>
  );
}
