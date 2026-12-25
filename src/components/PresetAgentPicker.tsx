import { useTranslation } from "react-i18next";
import { cn } from "../utils";
import { AgentIcon } from "./AgentIcon";

interface Props {
  agents: { key: string; display_name: string }[];
  /** Keys of the chosen agents; none chosen means all of them. */
  selected: string[];
  onChange: (keys: string[]) => void;
}

/** Which of a project's agents its presets are added to and removed from. */
export function PresetAgentPicker({ agents, selected, onChange }: Props) {
  const { t } = useTranslation();
  // One that was turned off since has no button here to take it out again.
  const others = (key: string) => selected.filter((k) => k !== key && agents.some((agent) => agent.key === k));
  return (
    <div className="flex flex-wrap items-center gap-1.5 p-1.5">
      <button
        type="button"
        aria-pressed={selected.length === 0}
        onClick={() => onChange([])}
        className={cn(
          "rounded-full px-2.5 py-0.5 text-[12px] font-medium transition-colors",
          selected.length === 0 ? "bg-accent text-white" : "bg-surface-hover text-muted hover:text-secondary"
        )}
      >
        {t("globalWorkspace.allAgents")}
      </button>
      {agents.map(({ key, display_name }) => {
        const active = selected.includes(key);
        return (
          <button
            key={key}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(active ? others(key) : [...others(key), key])}
            className={cn(
              "inline-flex items-center gap-1 rounded-full py-0.5 pl-1 pr-2.5 text-[12px] font-medium transition-colors",
              active ? "bg-accent-bg text-accent-light" : "bg-surface-hover text-muted hover:text-secondary"
            )}
          >
            <AgentIcon agentKey={key} displayName={display_name} className="h-4 w-4 rounded-full border-0 bg-transparent" />
            {display_name}
          </button>
        );
      })}
    </div>
  );
}
