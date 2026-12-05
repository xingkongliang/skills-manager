import { useCallback, useEffect, useMemo, useState, type MouseEvent } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Loader2,
  Search,
  X,
} from "lucide-react";
import { cn } from "../utils";
import * as api from "../lib/tauri";
import type { ManagedSkill, ProjectAgentTarget } from "../lib/tauri";
import { getErrorMessage } from "../lib/error";
import { normalizeSkillSearch, skillSearchMatches } from "../lib/skillSearch";
import { countHiddenSelected } from "../lib/selectionVisibility";
import {
  classifySkill,
  targetsToInstall,
  type PickerContext,
  type ProjectPickerContext,
} from "../lib/skillPickerStatus";
import {
  UNTAGGED_FILTER,
} from "../lib/skillTags";
import { AgentIcon } from "./AgentIcon";
import { SkillPickerRow } from "./SkillPickerRow";
import { SourcePicker } from "./SourcePicker";
import { TagFilterMenu } from "./TagFilterMenu";
import { ActiveFilterChips } from "./ActiveFilterChips";
import { activeFilterList, countTags } from "../lib/activeFilters";
import { channelLabel, channelsForSkills } from "../lib/skillChannels";
import { getSkillSourceInfo, sourceCandidates } from "../lib/skillSource";

const VISIBLE_TARGET_ICON_LIMIT = 5;

export interface GlobalSheetTarget {
  kind: "global";
  agentKey: string;
  agentDisplayName: string;
  installedSkillIds: Set<string>;
}

export interface ProjectSheetTarget {
  kind: "project";
  projectId: string;
  projectName: string;
  exportTargets: ProjectAgentTarget[];
  /** dir/relative_path names already used in the project, keyed by agent */
  projectSkillDirNamesByAgent: Record<string, string[]>;
  /** managed skill ids already installed in the project, keyed by agent */
  projectCenterSkillIdsByAgent: Record<string, string[]>;
  /** Initial target agent selection (precomputed by caller using last-used > default > empty). */
  initialSelectedAgents: string[];
  /** Persist this selection as the per-project last-used set. */
  onPersistLastUsed: (agents: string[]) => void;
}

interface Props {
  open: boolean;
  onClose: () => void;
  target: GlobalSheetTarget | ProjectSheetTarget;
  managedSkills: ManagedSkill[];
  /** Called after one or more skills successfully installed. */
  onInstalled: () => Promise<void> | void;
}

export function AddSkillsSheet(props: Props) {
  if (!props.open) return null;
  return createPortal(<AddSkillsSheetBody {...props} />, document.body);
}

function AddSkillsSheetBody({ onClose, target, managedSkills, onInstalled }: Props) {
  const { t } = useTranslation();
  const [search, setSearch] = useState("");
  const [tagFilters, setTagFilters] = useState<Set<string>>(new Set());
  // Channels (`source_type`) and Sources (the upstream a skill came from) are
  // different filters; My Skills names them the same way.
  const [channelFilters, setChannelFilters] = useState<Set<string>>(new Set());
  const [sourceSelection, setSourceSelection] = useState<Set<string>>(new Set());
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [anchorId, setAnchorId] = useState<string | null>(null);
  const [installing, setInstalling] = useState(false);

  const initialAgents = target.kind === "project" ? target.initialSelectedAgents : [];
  const [selectedAgents, setSelectedAgents] = useState<string[]>(initialAgents);
  const [showInactiveAgents, setShowInactiveAgents] = useState(false);

  const [dirNameMap, setDirNameMap] = useState<Record<string, string>>({});
  const [dirNameMapError, setDirNameMapError] = useState(false);
  const [dirNameMapLoading, setDirNameMapLoading] = useState(target.kind === "project");

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !installing) onClose();
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [installing, onClose]);

  // For project mode: precompute slugified dir names for managed skills
  useEffect(() => {
    if (target.kind !== "project") return;
    let cancelled = false;
    const load = async () => {
      const names = managedSkills.map((s) => s.name);
      if (names.length === 0) {
        if (!cancelled) {
          setDirNameMap({});
          setDirNameMapError(false);
          setDirNameMapLoading(false);
        }
        return;
      }
      setDirNameMapLoading(true);
      try {
        const slugified = await api.slugifySkillNames(names);
        if (cancelled) return;
        const map: Record<string, string> = {};
        managedSkills.forEach((s, i) => {
          map[s.id] = slugified[i];
        });
        setDirNameMap(map);
        setDirNameMapError(false);
      } catch {
        if (cancelled) return;
        setDirNameMap({});
        setDirNameMapError(true);
      } finally {
        if (!cancelled) setDirNameMapLoading(false);
      }
    };
    load();
    return () => {
      cancelled = true;
    };
  }, [managedSkills, target.kind]);

  const ctx: PickerContext = useMemo(() => {
    if (target.kind === "global") {
      return {
        kind: "global",
        installedSkillIds: target.installedSkillIds,
      };
    }
    return {
      kind: "project",
      selectedAgents,
      projectSkillDirNamesByAgent: target.projectSkillDirNamesByAgent,
      projectCenterSkillIdsByAgent: target.projectCenterSkillIdsByAgent,
      dirNameMap,
      dirNameMapError,
    };
  }, [target, selectedAgents, dirNameMap, dirNameMapError]);

  const allTags = useMemo(() => {
    const tags = new Set<string>();
    for (const skill of managedSkills) {
      for (const tag of skill.tags) {
        if (tag.trim()) tags.add(tag);
      }
    }
    return Array.from(tags).sort((a, b) => a.localeCompare(b));
  }, [managedSkills]);

  // Same list, same order as My Skills: the shared pills own both.
  const channels = useMemo(() => channelsForSkills(managedSkills), [managedSkills]);

  const sourceLabel = useCallback((source: string) => channelLabel(t, source), [t]);

  const filtered = useMemo(() => {
    const q = normalizeSkillSearch(search);
    const hasUntagged = tagFilters.has(UNTAGGED_FILTER);
    const tagSelected = tagFilters.size > 0;
    return managedSkills.filter((skill) => {
      if (!skillSearchMatches(q, [skill.name, skill.description])) return false;
      if (channelFilters.size > 0 && !channelFilters.has(skill.source_type)) return false;
      if (tagSelected) {
        const matchUntagged = hasUntagged && skill.tags.length === 0;
        const matchTag = skill.tags.some((tag) => tagFilters.has(tag));
        if (!matchUntagged && !matchTag) return false;
      }
      return true;
    });
  }, [managedSkills, search, channelFilters, tagFilters]);

  // Candidates before the Source filter is applied, or picking one Source would
  // remove the others from the menu needed to switch. Same rule as My Skills.
  const sourceOptions = useMemo(() => sourceCandidates(filtered), [filtered]);
  const visible = useMemo(
    () =>
      sourceSelection.size === 0
        ? filtered
        : filtered.filter((skill) => sourceSelection.has(getSkillSourceInfo(skill).key)),
    [filtered, sourceSelection]
  );

  // Selected skills the filters have hidden. They are still installed, so the
  // footer has to say so rather than let the count disagree with the rows.
  // The drawer has no collapsed groups, so every skill in `visible` has a row.
  const hiddenSelectedCount = useMemo(
    () => countHiddenSelected(selectedIds, visible.map((skill) => skill.id)),
    [selectedIds, visible]
  );

  // Sort: available first, then installed/conflict/unavailable (greyed out at bottom)
  const ordered = useMemo(() => {
    const statusOrder = { available: 0, conflict: 1, installed: 2, unavailable: 3 } as const;
    return [...visible].sort((a, b) => {
      const sa = classifySkill(a, ctx);
      const sb = classifySkill(b, ctx);
      if (sa !== sb) return statusOrder[sa] - statusOrder[sb];
      return a.name.localeCompare(b.name);
    });
  }, [visible, ctx]);

  // IDs of skills the user can add (status "available") in the current filtered view.
  const availableIds = useMemo(
    () => ordered.filter((s) => classifySkill(s, ctx) === "available").map((s) => s.id),
    [ordered, ctx],
  );
  const allAvailableSelected =
    availableIds.length > 0 && availableIds.every((id) => selectedIds.has(id));

  const toggleSelectAll = () => {
    if (availableIds.length === 0) return;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (allAvailableSelected) {
        for (const id of availableIds) next.delete(id);
      } else {
        for (const id of availableIds) next.add(id);
      }
      return next;
    });
  };

  const skillsHaveUntagged = useMemo(
    () => managedSkills.some((s) => s.tags.length === 0),
    [managedSkills],
  );
  const tagCounts = useMemo(() => countTags(managedSkills), [managedSkills]);
  const sourceLabels = useMemo(
    () => new Map(sourceCandidates(managedSkills).map((candidate) => [candidate.key, candidate.label])),
    [managedSkills],
  );

  const toggleSelect = (id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  // Normal click toggles one row and moves the shift-click anchor there.
  const handleRowClick = (index: number) => (e: MouseEvent<HTMLDivElement>) => {
    const skill = ordered[index];
    if (e.shiftKey && anchorId) {
      const anchorIndex = ordered.findIndex((s) => s.id === anchorId);
      if (anchorIndex !== -1) {
        const [lo, hi] = anchorIndex <= index ? [anchorIndex, index] : [index, anchorIndex];
        const rangeIds = ordered
          .slice(lo, hi + 1)
          .map((s) => s.id)
          .filter((id) => availableIds.includes(id));
        if (rangeIds.length > 0) {
          const alreadyAllSelected = rangeIds.every((id) => selectedIds.has(id));
          setSelectedIds((prev) => {
            const next = new Set(prev);
            for (const id of rangeIds) {
              if (alreadyAllSelected) next.delete(id);
              else next.add(id);
            }
            return next;
          });
          return;
        }
      }
    }
    toggleSelect(skill.id);
    setAnchorId(skill.id);
  };

  const toggleChannelFilter = (channel: string) => {
    setChannelFilters((prev) => {
      const next = new Set(prev);
      if (next.has(channel)) next.delete(channel);
      else next.add(channel);
      return next;
    });
  };

  const toggleTagFilter = (tag: string) => {
    setTagFilters((prev) => {
      const next = new Set(prev);
      if (next.has(tag)) next.delete(tag);
      else next.add(tag);
      return next;
    });
  };

  const activeFilters = activeFilterList({
    t,
    channels: channelFilters,
    onRemoveChannel: toggleChannelFilter,
    sources: sourceSelection,
    sourceLabels,
    onRemoveSource: (key) =>
      setSourceSelection((prev) => {
        const next = new Set(prev);
        next.delete(key);
        return next;
      }),
    tags: tagFilters,
    onRemoveTag: toggleTagFilter,
  });

  const toggleAgent = (key: string) => {
    setSelectedAgents((prev) => {
      const next = prev.includes(key) ? prev.filter((k) => k !== key) : [...prev, key];
      if (target.kind === "project") {
        target.onPersistLastUsed(next);
      }
      return next;
    });
  };

  const setAllEnabledAgents = (next: string[]) => {
    setSelectedAgents(next);
    if (target.kind === "project") {
      target.onPersistLastUsed(next);
    }
  };

  const selectableSelected = useMemo(
    () => Array.from(selectedIds).filter((id) => {
      const skill = managedSkills.find((s) => s.id === id);
      if (!skill) return false;
      return classifySkill(skill, ctx) === "available";
    }),
    [selectedIds, managedSkills, ctx],
  );

  const projectCtx = ctx.kind === "project" ? (ctx as ProjectPickerContext) : null;
  const projectNamesReady = target.kind !== "project" || dirNameMapError || !dirNameMapLoading;
  const enabledTargets = target.kind === "project"
    ? target.exportTargets.filter((tt) => tt.installed && tt.enabled)
    : [];
  const inactiveTargets = target.kind === "project"
    ? target.exportTargets.filter((tt) => !tt.installed || !tt.enabled)
    : [];

  const renderAgentIcons = (
    agents: { key: string; display_name: string }[],
    options: { dim?: string; limit?: number } = {},
  ) => {
    const dim = options.dim ?? "h-6 w-6";
    const limit = options.limit ?? VISIBLE_TARGET_ICON_LIMIT;
    const visible = agents.slice(0, limit);
    const hiddenCount = agents.length - visible.length;

    return (
      <span className="flex shrink-0 items-center -space-x-1.5">
        {visible.map((agent) => (
          <AgentIcon
            key={agent.key}
            agentKey={agent.key}
            displayName={agent.display_name}
            className={cn(
              dim,
              "rounded-[4px] border border-bg-secondary bg-surface shadow-[0_0_0_1px_var(--color-border-subtle)]",
            )}
          />
        ))}
        {hiddenCount > 0 && (
          <span
            className={cn(
              dim,
              "inline-flex items-center justify-center rounded-[4px] border border-bg-secondary bg-surface text-[10px] font-medium text-muted shadow-[0_0_0_1px_var(--color-border-subtle)]",
            )}
            title={`+${hiddenCount}`}
          >
            +{hiddenCount}
          </span>
        )}
      </span>
    );
  };

  const ctaLabel = (() => {
    const count = selectableSelected.length;
    if (target.kind === "global") {
      return count === 0
        ? t("addFromLibrary.ctaEmpty", { agent: target.agentDisplayName })
        : t("addFromLibrary.ctaGlobal", { count, agent: target.agentDisplayName });
    }
    if (selectedAgents.length === 0) {
      return t("addFromLibrary.ctaNoTarget");
    }
    return count === 0
      ? t("addFromLibrary.ctaEmptyProject", { count: selectedAgents.length })
      : t("addFromLibrary.ctaProject", { count, agentCount: selectedAgents.length });
  })();

  const handleInstall = async () => {
    if (selectableSelected.length === 0) return;
    setInstalling(true);
    let ok = 0;
    let failed = 0;
    const failures: string[] = [];
    try {
      if (target.kind === "global") {
        for (const id of selectableSelected) {
          try {
            await api.syncSkillToTool(id, target.agentKey);
            ok++;
          } catch (e) {
            failed++;
            failures.push(getErrorMessage(e, t("common.error")));
          }
        }
      } else {
        if (selectedAgents.length === 0) {
          toast.error(t("addFromLibrary.errors.noTarget"));
          setInstalling(false);
          return;
        }
        if (!projectCtx || !projectNamesReady) return;
        for (const id of selectableSelected) {
          try {
            const skill = managedSkills.find((s) => s.id === id);
            if (!skill) continue;
            const agents = targetsToInstall(skill, projectCtx);
            if (agents.length === 0) continue;
            await api.exportSkillToProject(id, target.projectId, agents);
            ok++;
          } catch (e) {
            failed++;
            failures.push(getErrorMessage(e, t("common.error")));
          }
        }
      }
      if (ok > 0) {
        toast.success(t("addFromLibrary.toastInstalled", { count: ok }));
        setSelectedIds(new Set());
      }
      if (failed > 0) {
        // Surface why. A refusal carries the path it protected and what to do
        // about it (#363); collapsing that to a bare count leaves the user with
        // no idea which skill failed or how to resolve it.
        const detail = failures[0];
        toast.error(
          failed === 1 && detail
            ? detail
            : [t("addFromLibrary.toastFailed", { count: failed }), detail]
                .filter(Boolean)
                .join(" — "),
        );
      }
      await onInstalled();
      if (failed === 0) onClose();
    } catch (e) {
      toast.error(getErrorMessage(e, t("common.error")));
    } finally {
      setInstalling(false);
    }
  };

  const targetSummary = (() => {
    if (target.kind === "global") {
      return (
        <div className="flex items-center gap-2 text-[12px] text-muted">
          <span className="shrink-0">{t("addFromLibrary.targetLabel")}</span>
          <span className="inline-flex min-w-0 items-center gap-2 rounded-md border border-border-subtle bg-surface px-2.5 py-1 text-[12px] font-medium text-secondary">
            {renderAgentIcons([{ key: target.agentKey, display_name: target.agentDisplayName }], {
              dim: "h-5 w-5",
              limit: 1,
            })}
            <span className="truncate">{target.agentDisplayName}</span>
          </span>
        </div>
      );
    }

    const allSelected =
      enabledTargets.length > 0 && enabledTargets.every((tt) => selectedAgents.includes(tt.key));
    const toggleAll = () => {
      if (allSelected) {
        setAllEnabledAgents([]);
      } else {
        setAllEnabledAgents(enabledTargets.map((tt) => tt.key));
      }
    };

    return (
      <div className="space-y-2">
        <div className="flex items-start gap-2 text-[12px]">
          <span className="shrink-0 pt-1 text-muted">{t("addFromLibrary.targetLabel")}</span>
          <div className="min-w-0 flex-1">
            {enabledTargets.length === 0 ? (
              <span className="inline-flex items-center rounded-md border border-dashed border-border px-2.5 py-1 italic text-muted">
                {t("addFromLibrary.noTargetSelected")}
              </span>
            ) : (
              <div className="flex flex-wrap items-center gap-1.5">
                {enabledTargets.map((tt) => {
                  const active = selectedAgents.includes(tt.key);
                  return (
                    <button
                      key={tt.key}
                      type="button"
                      onClick={() => toggleAgent(tt.key)}
                      aria-pressed={active}
                      title={tt.display_name}
                      className={cn(
                        "inline-flex items-center gap-1.5 rounded-full border py-1 pl-1 pr-2.5 text-[12px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent",
                        active
                          ? "border-border-strong bg-surface-active text-primary"
                          : "border-border-subtle bg-surface text-muted hover:bg-surface-hover hover:text-secondary",
                      )}
                    >
                      <span className="relative inline-flex">
                        <AgentIcon
                          agentKey={tt.key}
                          displayName={tt.display_name}
                          className={cn(
                            "h-5 w-5 rounded-full border-0 bg-transparent",
                            !active && "opacity-60",
                          )}
                        />
                        {active && (
                          <span className="absolute -right-0.5 -top-0.5 inline-flex h-3 w-3 items-center justify-center rounded-full bg-accent text-on-accent">
                            <CheckCircle2 className="h-2.5 w-2.5" strokeWidth={3} />
                          </span>
                        )}
                      </span>
                      <span>{tt.display_name}</span>
                    </button>
                  );
                })}
              </div>
            )}
          </div>
          {enabledTargets.length > 0 && (
            <button
              type="button"
              onClick={toggleAll}
              className="shrink-0 pt-1 text-[12px] text-primary underline decoration-border-strong underline-offset-4 transition-colors hover:decoration-current"
            >
              {allSelected ? t("addFromLibrary.clearTargets") : t("addFromLibrary.selectAllTargets")}
            </button>
          )}
        </div>
        {inactiveTargets.length > 0 && (
          <div className="ml-12">
            <button
              type="button"
              onClick={() => setShowInactiveAgents((prev) => !prev)}
              className="inline-flex items-center gap-1 text-[12px] text-muted transition-colors hover:text-secondary"
            >
              {showInactiveAgents ? (
                <ChevronDown className="h-3 w-3" />
              ) : (
                <ChevronRight className="h-3 w-3" />
              )}
              <span>{t("project.moreAgents", { count: inactiveTargets.length })}</span>
            </button>
            {showInactiveAgents && (
              <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                {inactiveTargets.map((tt) => (
                  <span
                    key={tt.key}
                    title={t("addFromLibrary.tooltip.unavailable")}
                    className="inline-flex cursor-not-allowed items-center gap-1.5 rounded-full border border-border-subtle bg-background py-1 pl-1 pr-2.5 text-[12px] font-medium text-muted opacity-55"
                  >
                    <AgentIcon
                      agentKey={tt.key}
                      displayName={tt.display_name}
                      className="h-5 w-5 rounded-full border-0 bg-transparent"
                    />
                    <span>{tt.display_name}</span>
                  </span>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    );
  })();

  return (
    <div className="fixed inset-0 z-50">
      <div
        className="absolute inset-0 bg-black/30 dark:bg-black/60"
        onClick={() => !installing && onClose()}
      />
      <div className="absolute right-0 top-0 flex h-full w-full max-w-[480px] flex-col overflow-hidden border-l border-border-subtle bg-bg-secondary shadow-overlay">
        <div className="flex shrink-0 items-start justify-between gap-3 border-b border-border-subtle px-5 py-4">
          <div className="min-w-0 flex-1">
            <h2 className="text-[14px] font-medium text-primary">
              {t("addFromLibrary.title")}
            </h2>
            <div className="mt-2">{targetSummary}</div>
          </div>
          <button
            onClick={onClose}
            disabled={installing}
            className="shrink-0 rounded-md p-1.5 text-muted transition-colors hover:bg-surface-hover hover:text-secondary disabled:opacity-50"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="shrink-0 border-b border-border-subtle px-5 py-3">
          <div className="relative">
            <Search className="absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted" />
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t("addFromLibrary.searchPlaceholder")}
              className="app-input w-full pl-9"
              autoFocus
            />
          </div>

          {/* Same menus, same order as My Skills: Source, then Tags. */}
          <div className="mt-2 flex flex-wrap items-center gap-2">
            <SourcePicker
              channels={channels}
              selectedChannels={channelFilters}
              onToggleChannel={toggleChannelFilter}
              candidates={sourceOptions}
              selected={sourceSelection}
              onChange={setSourceSelection}
              onClear={() => {
                setChannelFilters(new Set());
                setSourceSelection(new Set());
              }}
            />
            <TagFilterMenu
              tags={allTags}
              counts={tagCounts}
              selected={tagFilters}
              onToggle={toggleTagFilter}
              onClear={() => setTagFilters(new Set())}
              hasUntagged={skillsHaveUntagged}
            />
          </div>

          <ActiveFilterChips
            filters={activeFilters}
            onClearAll={() => {
              setChannelFilters(new Set());
              setSourceSelection(new Set());
              setTagFilters(new Set());
            }}
            className="mt-2"
          />
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto scrollbar-hide">
          {ordered.length === 0 ? (
            <div className="px-5 py-12 text-center text-[13px] text-muted">
              {managedSkills.length === 0
                ? t("addFromLibrary.emptyLibrary")
                : t("addFromLibrary.emptyMatch")}
            </div>
          ) : (
            <div className="divide-y divide-border-subtle">
              {ordered.map((skill, index) => {
                const status = classifySkill(skill, ctx);
                return (
                  <SkillPickerRow
                    key={skill.id}
                    skill={skill}
                    status={status}
                    allTags={allTags}
                    sourceLabel={sourceLabel(skill.source_type)}
                    selected={selectedIds.has(skill.id)}
                    onToggle={handleRowClick(index)}
                  />
                );
              })}
            </div>
          )}
        </div>

        <div className="shrink-0 border-t border-border-subtle bg-bg-secondary px-5 py-3">
          <div className="mb-2 flex items-center justify-between gap-2">
            <span className="truncate text-[12px] text-muted">
              {selectableSelected.length > 0
                ? t("addFromLibrary.selectedCount", { count: selectableSelected.length })
                : t("addFromLibrary.shiftHint")}
              {hiddenSelectedCount > 0 &&
                ` ${t("addFromLibrary.hiddenByFilters", { count: hiddenSelectedCount })}`}
            </span>
            <button
              type="button"
              onClick={toggleSelectAll}
              disabled={availableIds.length === 0}
              className="shrink-0 rounded-md px-2.5 py-1 text-[12px] font-medium text-muted transition-colors hover:bg-surface-hover hover:text-secondary disabled:opacity-50"
            >
              {allAvailableSelected
                ? t("addFromLibrary.deselectAllSkills")
                : t("addFromLibrary.selectAllSkills")}
            </button>
          </div>
          <button
            onClick={handleInstall}
            disabled={
              installing ||
              !projectNamesReady ||
              selectableSelected.length === 0 ||
              (target.kind === "project" && selectedAgents.length === 0)
            }
            className="inline-flex w-full items-center justify-center gap-1.5 rounded-md bg-accent px-3 py-2.5 text-[13px] font-medium text-on-accent transition-colors hover:bg-accent-hover disabled:cursor-not-allowed disabled:opacity-50"
          >
            {installing ? <Loader2 className="h-4 w-4 animate-spin" /> : null}
            {ctaLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
