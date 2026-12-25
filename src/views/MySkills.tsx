import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Search,
  LayoutGrid,
  List,
  CheckCircle2,
  Github,
  HardDrive,
  Globe,
  Layers,
  RefreshCw,
  RotateCcw,
  GitBranch,
  ArrowUpCircle,
  Wrench,
  Loader2,
  SquareCheck,
  Square,
  GripVertical,
  Circle,
  ChevronDown,
  ChevronRight,
  FolderTree,
  Pencil,
  Share2,
  Tag,
  Trash2,
  Download,
  Plus,
  X,
} from "lucide-react";
import { open as dialogOpen } from "@tauri-apps/plugin-dialog";
import { useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { cn, keepAvailable } from "../utils";
import { warnKeptCopies } from "../lib/keptCopies";
import { useApp } from "../context/AppContext";
import { useSkillViewMode } from "../hooks/useSkillViewMode";
import { useMultiSelect } from "../hooks/useMultiSelect";
import { useGuardedRemoval } from "../hooks/useGuardedRemoval";
import { usePresetAdd } from "../hooks/usePresetAdd";
import { alsoReadBy, readersOf } from "../lib/sharedFolders";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { TagRenameDialog } from "../components/TagRenameDialog";
import { SkillDetailPanel } from "../components/SkillDetailPanel";
import { HeldBackDialog } from "../components/HeldBackDialog";
import { MultiSelectToolbar } from "../components/MultiSelectToolbar";
import { AgentControlSetupCard } from "../components/AgentControlSetupCard";
import { NewRepoSkillsNotice } from "../components/NewRepoSkillsNotice";
import { BatchTagDialog } from "../components/BatchTagDialog";
import { BatchSyncAgentDialog } from "../components/BatchSyncAgentDialog";
import { AgentDots, type AgentDot } from "../components/AgentDots";
import { ToggleSwitch } from "../components/ToggleSwitch";
import { CardActionMenu, type CardAction } from "../components/CardActionMenu";
import { SkillTagEditor } from "../components/SkillTagEditor";
import { SkillNoteEditor } from "../components/SkillNoteEditor";
import * as api from "../lib/tauri";
import { getTagColor, pruneStaleTagFilters, UNTAGGED_FILTER } from "../lib/skillTags";
import type {
  ManagedSkill,
  Preset,
  ToolInfo,
  GitBackupStatus,
} from "../lib/tauri";
import { getErrorMessage } from "../lib/error";
import { getPresetIconOption } from "../lib/presetIcons";
import { normalizeSkillSearch, skillSearchMatches } from "../lib/skillSearch";
import { countHiddenSelected, hiddenSelectionTexts } from "../lib/selectionVisibility";
import { buildSkillRows, renderedSkillIds, type SkillListRow } from "../lib/skillRows";
import { FilterMenu } from "../components/FilterMenu";
import { filtersOf, useSessionState } from "../hooks/useSessionState";
import { TagFilterPills } from "../components/TagFilterPills";
import { deployMissing, isDeployedTo } from "../lib/deployMissing";
import {
  buildSourceGroups,
  getSkillSourceInfo,
} from "../lib/skillSource";
import {
  DndContext,
  closestCenter,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import {
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  rectSortingStrategy,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";

interface SortableSkillItemProps {
  id: string;
  disabled: boolean;
  className?: string;
  /** Overrides the handle styling (grid cards render it inside the status-dot slot). */
  handleClassName?: string;
  handleTitle?: string;
  children: (dragHandle: React.ReactNode) => React.ReactNode;
}

const canRefresh = (skill: ManagedSkill) =>
  skill.source_type === "git" ||
  skill.source_type === "skillssh" ||
  ((skill.source_type === "local" || skill.source_type === "import") && !!skill.source_ref);

const hasUpdate = (skill: ManagedSkill) =>
  skill.update_status === "update_available" && canRefresh(skill);

function SortableSkillItem({
  id,
  disabled,
  className,
  handleClassName,
  handleTitle,
  children,
}: SortableSkillItemProps) {
  const {
    attributes,
    listeners,
    setNodeRef,
    setActivatorNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({ id, disabled });

  const style = {
    transform: CSS.Transform.toString(transform),
    transition,
    opacity: isDragging ? 0.5 : undefined,
  };

  const handle = !disabled ? (
    <div
      ref={setActivatorNodeRef}
      {...attributes}
      {...listeners}
      onClick={(e) => e.stopPropagation()}
      title={handleTitle}
      className={
        handleClassName ??
        "flex cursor-grab items-center justify-center rounded-md p-1 text-faint transition-colors hover:bg-surface-hover hover:text-muted active:cursor-grabbing"
      }
    >
      <GripVertical className="h-4 w-4" />
    </div>
  ) : null;

  return (
    <div ref={setNodeRef} style={style} className={cn("h-full", className)}>
      {children(handle)}
    </div>
  );
}

function getToolDisplayName(toolKey: string, tools: ToolInfo[]) {
  return tools.find((tool) => tool.key === toolKey)?.display_name || toolKey;
}

function centralDirName(skill: ManagedSkill) {
  return skill.central_path.split(/[\\/]/).filter(Boolean).pop() || skill.name;
}

/** The library, or with `preset` the page to edit that preset. */
export function MySkills({ preset: viewedPreset = null }: { preset?: Preset | null }) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const {
    presets,
    tools,
    managedSkills: skills,
    refreshPresets,
    refreshManagedSkills,
    refreshTools,
    detailSkillId,
    openSkillDetailById,
    closeSkillDetail,
    projects,
    refreshProjects,
    heldBack,
    setHeldBack,
  } = useApp();
  const [viewMode, setViewMode, groupBySource, setGroupBySource] = useSkillViewMode();
  // Grouping is a view preference, so it persists; which groups are open is
  // session state, because a group the user expanded once is not a statement
  // about the next launch.
  // Explicit open/closed choice per source. A source the user never touched
  // keeps its default: a group of one starts open, since collapsing it by
  // default would hide the only skill it holds without saving a row.
  const [groupOpen, setGroupOpen] = useState<Record<string, boolean>>({});
  // What the page is searched and filtered by comes back with the user, each
  // preset's page and the library for themselves.
  const page = filtersOf(viewedPreset?.id);
  const [sourceSelection, setSourceSelection] = useSessionState<Set<string>>(`${page}sources`, new Set());
  const [filterMode, setFilterMode] = useSessionState<"all" | "enabled" | "available">(`${page}mode`, "all");
  // Which channel (`source_type`) a skill came through — git, skills.sh, a
  // site, a local install, an import. Distinct from the Source grouping below.
  const [channelFilters, setChannelFilters] = useSessionState<Set<string>>(`${page}channels`, new Set());
  const [updatesOnly, setUpdatesOnly] = useSessionState(`${page}updates`, false);
  /** The update the user has been asked to confirm, and what it would remove. */
  const [pendingRemoval, setPendingRemoval] = useState<{
    skill: ManagedSkill;
    removals: api.PendingRemoval[];
    approval: string | null;
    /** Set when the pending replacement is a relink, so confirming re-uses the
     *  directory the user already chose instead of asking for it again. */
    relinkSource?: string;
  } | null>(null);
  const pendingRemovalOverwrites =
    pendingRemoval?.removals.some((r) => r.kind === "overwritten") ?? false;
  const [tagFilters, setTagFilters] = useSessionState<Set<string>>(`${page}tags`, new Set());
  const [allTags, setAllTags] = useState<string[]>([]);
  // Tag management from the filter bar (#233): right-click a tag pill to
  // rename (dialog) or delete (confirm). Left-click stays "filter only".
  const [tagMenu, setTagMenu] = useState<{ tag: string; x: number; y: number } | null>(null);
  const [tagToRename, setTagToRename] = useState<string | null>(null);
  const [tagToDelete, setTagToDelete] = useState<string | null>(null);
  const [search, setSearch] = useSessionState(`${page}search`, "");
  const [deletingIds, setDeletingIds] = useState<Set<string>>(new Set());
  const refreshAfterDeleteRef = useRef<number | null>(null);
  const [batchDeleteConfirm, setBatchDeleteConfirm] = useState(false);
  const [batchTagDialogOpen, setBatchTagDialogOpen] = useState(false);
  const [batchSyncDialogOpen, setBatchSyncDialogOpen] = useState(false);
  const [batchToggling, setBatchToggling] = useState(false);
  const [checkingAll, setCheckingAll] = useState(false);
  const [checkingSkillId, setCheckingSkillId] = useState<string | null>(null);
  const [updatingSkillId, setUpdatingSkillId] = useState<string | null>(null);
  const [batchUpdating, setBatchUpdating] = useState(false);
  const [togglingTarget, setTogglingTarget] = useState<{ skillId: string; tool: string } | null>(null);
  const { attempt: attemptRemoval, dialog: removalDialog } = useGuardedRemoval();
  const [gitStatus, setGitStatus] = useState<GitBackupStatus | null>(null);
  const [gitRemoteConfig, setGitRemoteConfig] = useState("");
  const [tagEditSkillId, setTagEditSkillId] = useState<string | null>(null);
  const [menuSkillId, setMenuSkillId] = useState<string | null>(null);
  const [agentsMenuSkillId, setAgentsMenuSkillId] = useState<string | null>(null);
  const [skillToDelete, setSkillToDelete] = useState<ManagedSkill | null>(null);
  const [tagInput, setTagInput] = useState("");
  const [noteEditSkillId, setNoteEditSkillId] = useState<string | null>(null);
  const [noteInput, setNoteInput] = useState("");

  const [presetSkillOrder, setPresetSkillOrder] = useState<string[]>([]);
  // The order on screen when a switch was first used. Cards keep it, so that
  // they do not jump away from under the pointer; dragging or leaving the page
  // drops it.
  const [heldOrder, setHeldOrder] = useState<string[] | null>(null);

  // Fetch sort order whenever the preset changes
  useEffect(() => {
    if (!viewedPreset) {
      setPresetSkillOrder([]);
      return;
    }
    api.getPresetSkillOrder(viewedPreset.id).then(setPresetSkillOrder).catch(() => {});
  }, [viewedPreset, skills]);

  // Skills with an unresolved sync conflict get a "needs attention" badge
  // that jumps to the Backup page (merge-engine design §4 UI).
  const [conflictIds, setConflictIds] = useState<Set<string>>(new Set());
  useEffect(() => {
    api.gitBackupPendingConflicts()
      .then((rows) => setConflictIds(new Set(rows.map((row) => row.skill_id))))
      .catch(() => setConflictIds(new Set()));
  }, [skills]);

  const refreshAllTags = async () => {
    try {
      const tags = await api.getAllTags();
      setAllTags(tags);
    } catch {
      // not critical
    }
  };

  useEffect(() => {
    refreshAllTags();
  }, [skills]);

  // Prune filters whose control disappeared (e.g. its last skill was deleted),
  // otherwise a stale filter silently hides everything. An empty skill list
  // says nothing about which are valid, so wait for one before pruning.
  // A tag still carried by a loaded skill counts as available even when it is
  // missing from `allTags`: that list is refetched asynchronously and lags
  // `skills`, and in that window a rename would otherwise drop the filter that
  // `replaceTagInFilters` just moved onto the new name.
  useEffect(() => {
    if (skills.length === 0) return;
    const available = [...allTags, ...skills.flatMap((skill) => skill.tags)];
    // Without any tag there is no tag row to show "untagged" on.
    const hasUntagged = available.length > 0 && skills.some((skill) => skill.tags.length === 0);
    setTagFilters((prev) => pruneStaleTagFilters(prev, available, hasUntagged));
    setChannelFilters((prev) => keepAvailable(prev, skills.map((skill) => skill.source_type)));
    setSourceSelection((prev) => keepAvailable(prev, skills.map((skill) => getSkillSourceInfo(skill).key)));
  }, [allTags, skills, setTagFilters, setChannelFilters, setSourceSelection]);

  // Close the tag context menu on Escape (click-outside is handled by its backdrop).
  useEffect(() => {
    if (!tagMenu) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setTagMenu(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [tagMenu]);

  const toggleFilter = (set: Set<string>, value: string): Set<string> => {
    const next = new Set(set);
    if (next.has(value)) next.delete(value);
    else next.add(value);
    return next;
  };

  // Whether the untagged pill has anything to filter: an empty pill would lie.
  const hasUntaggedSkill = useMemo(() => skills.some((s) => s.tags.length === 0), [skills]);

  // One definition of "a search is in progress": the same normalization that
  // decides which skills match, so a query of `-` or `_` cannot open every
  // Source while filtering nothing.
  const normalizedQuery = normalizeSkillSearch(search);

  // A filter can outlive the control that set it (the tag row hides itself once
  // no tag is left), so the empty state carries the way out. `filterMode` is
  // reset too — its control never hides, but a button labelled "clear filters"
  // that leaves one of them on is a lie.
  const hasActiveFilters =
    normalizedQuery !== "" ||
    updatesOnly ||
    channelFilters.size > 0 ||
    tagFilters.size > 0 ||
    sourceSelection.size > 0 ||
    filterMode !== "all";
  const clearFilters = () => {
    setSearch("");
    setUpdatesOnly(false);
    setChannelFilters(new Set());
    setTagFilters(new Set());
    setSourceSelection(new Set());
    setFilterMode("all");
  };

  const skillDisplayNames = useMemo(() => {
    const nameCounts = new Map<string, number>();
    for (const skill of skills) {
      nameCounts.set(skill.name, (nameCounts.get(skill.name) || 0) + 1);
    }

    const displayNames = new Map<string, string>();
    for (const skill of skills) {
      const dirName = centralDirName(skill);
      displayNames.set(
        skill.id,
        (nameCounts.get(skill.name) || 0) > 1 && dirName !== skill.name
          ? dirName
          : skill.name
      );
    }
    return displayNames;
  }, [skills]);

  // The preset's own skills first, in the preset's order; then the rest by name.
  const presetOrder = useMemo(() => {
    if (!viewedPreset) return [];
    const position = new Map(presetSkillOrder.map((id, index) => [id, index]));
    const positionOf = (skill: ManagedSkill) => position.get(skill.id) ?? position.size;
    const outside = (skill: ManagedSkill) => (skill.preset_ids.includes(viewedPreset.id) ? 0 : 1);
    return [...skills]
      .sort((a, b) =>
        outside(a) - outside(b) ||
        positionOf(a) - positionOf(b) ||
        a.name.localeCompare(b.name))
      .map((skill) => skill.id);
  }, [skills, viewedPreset, presetSkillOrder]);
  // What the page shows: the held order, then skills that arrived since.
  const pageOrder = useMemo(
    () => (heldOrder ? [...new Set([...heldOrder, ...presetOrder])] : presetOrder),
    [heldOrder, presetOrder]
  );

  const { filtered, preSelectionSourceGroups } = useMemo(() => {
    const result = skills.filter((skill) => {
      const displayName = skillDisplayNames.get(skill.id) || skill.name;
      const matchesSearch = skillSearchMatches(normalizedQuery, [
        skill.name,
        displayName,
        centralDirName(skill),
        skill.description,
        skill.note,
      ]);
      if (!matchesSearch) return false;

      if (updatesOnly && !hasUpdate(skill)) return false;

      if (channelFilters.size > 0 && !channelFilters.has(skill.source_type)) return false;

      if (tagFilters.size > 0) {
        const wantUntagged = tagFilters.has(UNTAGGED_FILTER);
        const matchUntagged = wantUntagged && skill.tags.length === 0;
        const matchTag = skill.tags.some((t) => tagFilters.has(t));
        if (!matchUntagged && !matchTag) return false;
      }

      if (!viewedPreset) return true;

      const enabledInPreset = skill.preset_ids.includes(viewedPreset.id);
      if (filterMode === "enabled") return enabledInPreset;
      if (filterMode === "available") return !enabledInPreset;
      return true;
    });

    if (viewedPreset) {
      const rank = new Map(pageOrder.map((id, index) => [id, index]));
      const rankOf = (skill: ManagedSkill) => rank.get(skill.id) ?? rank.size;
      result.sort((a, b) => rankOf(a) - rankOf(b));
    }

    // The grouping to reuse below comes from the result *before* the source
    // selection is applied.
    const groups = buildSourceGroups(result);

    if (sourceSelection.size === 0) {
      return { filtered: result, preSelectionSourceGroups: groups };
    }

    return {
      filtered: result.filter((skill) => sourceSelection.has(getSkillSourceInfo(skill).key)),
      preSelectionSourceGroups: groups,
    };
  }, [skills, skillDisplayNames, normalizedQuery, updatesOnly, channelFilters, tagFilters, sourceSelection, filterMode, viewedPreset, pageOrder]);

  // Without a source selection the groups from above already describe
  // `filtered`; only a narrowing selection forces a rebuild. That rebuild must
  // keep the labels of the pre-selection groups: path labels are
  // disambiguated against the other paths, so a group rebuilt from the
  // survivors alone would read `skills` again instead of `a/skills`.
  const sourceGroups = useMemo(() => {
    if (!groupBySource) return null;
    if (sourceSelection.size === 0) return preSelectionSourceGroups;
    const labels = new Map(preSelectionSourceGroups.map((group) => [group.key, group.label]));
    return buildSourceGroups(filtered).map((group) => {
      const known = labels.get(group.key);
      return known === undefined ? group : { ...group, label: known };
    });
  }, [groupBySource, sourceSelection.size, preSelectionSourceGroups, filtered]);

  // A search forces every Source open: a query that matched something inside a
  // collapsed group would otherwise look like no match at all.
  const searching = normalizedQuery !== "";
  const sourceRows = useMemo<SkillListRow[]>(
    () =>
      buildSkillRows({
        groups: sourceGroups,
        skills: filtered,
        openBySource: groupOpen,
        searching,
      }),
    [sourceGroups, filtered, groupOpen, searching]
  );

  const pagePresetId = viewedPreset?.id ?? null;
  const heldBackSkills = (heldBack.presetId === pagePresetId ? heldBack.ids : []).flatMap((id) => {
    const skill = skills.find((s) => s.id === id);
    return skill ? [{ id, name: skillDisplayNames.get(id) || skill.name }] : [];
  });

  const [presetToAdd, setPresetToAdd] = useState<Preset | null>(null);
  const refreshDeployments = useCallback(async () => {
    await Promise.all([refreshManagedSkills(), refreshTools()]);
  }, [refreshManagedSkills, refreshTools]);
  const {
    add: addPreset,
    addingId: addingPresetId,
    dialog: presetBlockedDialog,
  } = usePresetAdd(refreshDeployments, viewedPreset?.id ?? "");

  const {
    isMultiSelect, setIsMultiSelect,
    selectedIds,
    toggleSelect,
    isAllSelected,
    anyDisabled,
    handleSelectAll,
    exitMultiSelect,
  } = useMultiSelect({
    items: skills,
    // Collapsing a group is a display choice, so the selection still covers the
    // whole filtered list: select-all and bulk delete must not be bounded by
    // which groups happen to be open.
    filtered,
    getKey: (s) => s.id,
    isItemActive: (s) => viewedPreset ? s.preset_ids.includes(viewedPreset.id) : true,
    filterSignal: JSON.stringify([
      search,
      updatesOnly,
      [...channelFilters].sort(),
      [...tagFilters].sort(),
      [...sourceSelection].sort(),
      filterMode,
      viewedPreset?.id ?? null,
    ]),
    escapeEnabled:
      !batchTagDialogOpen && !batchSyncDialogOpen && !batchDeleteConfirm &&
      heldBackSkills.length === 0 && !pendingRemoval && !presetToAdd && !presetBlockedDialog,
  });

  // Selected skills with no row on screen: the skills of a Source collapsed
  // after they were picked, the ones select-all swept up while collapsed, and
  // ones a filter no longer matches since they were picked (removing a tag the
  // tag filter is on, say). Bulk actions run on the selection, not on the
  // rendered rows, so this is the gap between what the user selected and what
  // they can count.
  const hiddenSelectedCount = useMemo(
    () =>
      isMultiSelect ? countHiddenSelected(selectedIds, renderedSkillIds(sourceRows)) : 0,
    [isMultiSelect, sourceRows, selectedIds]
  );
  const hiddenTexts = hiddenSelectionTexts(t, selectedIds.size, hiddenSelectedCount);

  const selectedSkill = useMemo(
    () => skills.find((skill) => skill.id === detailSkillId) || null,
    [detailSkillId, skills]
  );

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  const handleDragEnd = useCallback(
    async (event: DragEndEvent) => {
      const { active, over } = event;
      if (!over || active.id === over.id || !viewedPreset) return;

      // Move within the whole page's order, also when a filter hides part of
      // it, then keep the preset's own skills: only those have an order.
      const inPreset = new Set(
        skills.filter((s) => s.preset_ids.includes(viewedPreset.id)).map((s) => s.id)
      );
      const moving = [...pageOrder];
      const oldIndex = moving.indexOf(String(active.id));
      const newIndex = moving.indexOf(String(over.id));
      if (oldIndex === -1 || newIndex === -1 || !inPreset.has(String(active.id))) return;
      moving.splice(newIndex, 0, ...moving.splice(oldIndex, 1));
      const reordered = moving.filter((id) => inPreset.has(id));

      // Optimistic update
      setPresetSkillOrder(reordered);
      setHeldOrder(null);

      try {
        await api.reorderPresetSkills(viewedPreset.id, reordered);
      } catch {
        // Revert on failure
        await api.getPresetSkillOrder(viewedPreset.id).then(setPresetSkillOrder).catch(() => {});
      }
    },
    [skills, viewedPreset, pageOrder]
  );

  // Grouped order is source order, not the preset's order, so dragging would
  // move a skill to a position the user cannot see.
  const canDrag = !!viewedPreset && !groupBySource;

  const refreshGitStatus = useCallback(async () => {
    try {
      await api.gitBackupFetch().catch(() => {});
      const status = await api.gitBackupStatus();
      setGitStatus(status);
    } catch {
      // not critical
    }
  }, []);

  // Local-only status refresh: no `git fetch`, so it can fire from
  // dependency-driven effects without driving the file-watcher → refresh
  // → fetch feedback loop.
  const refreshGitStatusLocal = useCallback(async () => {
    try {
      const status = await api.gitBackupStatus();
      setGitStatus(status);
    } catch {
      // not critical
    }
  }, []);

  useEffect(() => {
    (async () => {
      const savedRemote = (await api.getSettings("git_backup_remote_url").catch(() => null))?.trim() || "";
      const status = await api.gitBackupStatus().catch(() => null);
      setGitStatus(status);
      // The saved setting is the single source of truth. Do not backfill from
      // `.git/config` — that made a cleared URL reappear after disconnect (#260).
      setGitRemoteConfig(savedRemote);
    })();
  }, []);

  useEffect(() => {
    const handleWindowFocus = () => {
      refreshGitStatus();
    };
    const handleVisibilityChange = () => {
      if (document.visibilityState === "visible") {
        refreshGitStatus();
      }
    };

    window.addEventListener("focus", handleWindowFocus);
    document.addEventListener("visibilitychange", handleVisibilityChange);
    return () => {
      window.removeEventListener("focus", handleWindowFocus);
      document.removeEventListener("visibilitychange", handleVisibilityChange);
    };
  }, [refreshGitStatus]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      refreshGitStatusLocal();
    }, 400);
    return () => window.clearTimeout(timer);
  }, [skills, refreshGitStatusLocal]);

  const handleToggleSkillTarget = useCallback(
    async (skill: ManagedSkill, toolKey: string, enabled: boolean) => {
      if (togglingTarget) return;
      setTogglingTarget({ skillId: skill.id, tool: toolKey });
      const displayName = getToolDisplayName(toolKey, tools);
      try {
        if (enabled) {
          await api.syncSkillToTool(skill.id, toolKey);
          toast.success(t("mySkills.targetInstalled", { name: skill.name, agent: displayName }));
          await refreshManagedSkills();
        } else {
          await attemptRemoval(
            (force) => api.unsyncSkillFromTool(skill.id, toolKey, force, readersOf(toolKey, tools)),
            async () => {
              toast.success(t("mySkills.targetUninstalled", { name: skill.name, agent: displayName }));
              await refreshManagedSkills();
            },
            alsoReadBy([toolKey], tools)
          );
        }
      } catch (error: unknown) {
        toast.error(getErrorMessage(error, t("common.error")));
        await refreshManagedSkills();
      } finally {
        setTogglingTarget(null);
      }
    },
    [togglingTarget, tools, t, refreshManagedSkills, attemptRemoval]
  );

  const scheduleRefreshAfterDelete = useCallback(() => {
    if (refreshAfterDeleteRef.current !== null) {
      window.clearTimeout(refreshAfterDeleteRef.current);
    }
    refreshAfterDeleteRef.current = window.setTimeout(() => {
      refreshAfterDeleteRef.current = null;
      void Promise.all([refreshManagedSkills(), refreshPresets()]);
    }, 300);
  }, [refreshManagedSkills, refreshPresets]);

  useEffect(() => {
    return () => {
      if (refreshAfterDeleteRef.current !== null) {
        window.clearTimeout(refreshAfterDeleteRef.current);
      }
    };
  }, []);

  const warnCopiesLeftByDelete = useCallback(
    (paths: string[]) => {
      if (paths.length === 0) return;
      toast.warning(t("mySkills.keptCopiesOnDelete", { paths: paths.slice(0, 3).join("、") }));
    },
    [t]
  );

  const handleDeleteSkill = useCallback(
    (skill: ManagedSkill) => {
      setDeletingIds((prev) => {
        if (prev.has(skill.id)) return prev;
        const next = new Set(prev);
        next.add(skill.id);
        return next;
      });
      void (async () => {
        try {
          const result = await api.deleteManagedSkill(skill.id);
          if (selectedSkill?.id === skill.id) closeSkillDetail();
          toast.success(`${skill.name} ${t("mySkills.deleted")}`);
          warnCopiesLeftByDelete(result.kept_copies);
        } catch (error: unknown) {
          toast.error(getErrorMessage(error, t("common.error")));
        } finally {
          setDeletingIds((prev) => {
            if (!prev.has(skill.id)) return prev;
            const next = new Set(prev);
            next.delete(skill.id);
            return next;
          });
          scheduleRefreshAfterDelete();
        }
      })();
    },
    [selectedSkill, closeSkillDetail, t, scheduleRefreshAfterDelete, warnCopiesLeftByDelete]
  );

  const handleBatchDelete = async () => {
    const ids = Array.from(selectedIds);
    try {
      const result = await api.deleteManagedSkills(ids);
      if (selectedSkill && ids.includes(selectedSkill.id) && !result.failed.includes(selectedSkill.id)) {
        closeSkillDetail();
      }
      if (result.deleted > 0) {
        toast.success(t("mySkills.batchDeleted", { count: result.deleted }));
      }
      if (result.failed.length > 0) {
        toast.error(t("mySkills.batchDeleteFailed", { count: result.failed.length }));
      }
      warnCopiesLeftByDelete(result.kept_copies);
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    } finally {
      exitMultiSelect();
      setBatchDeleteConfirm(false);
      await Promise.all([refreshManagedSkills(), refreshPresets()]);
    }
  };

  const handleBatchEditTags = async (adds: string[], removes: string[]) => {
    const selectedSkillsList = skills.filter((s) => selectedIds.has(s.id));
    let updated = 0;
    let failed = 0;
    for (const skill of selectedSkillsList) {
      const removeSet = new Set(removes);
      const remaining = skill.tags.filter((tag) => !removeSet.has(tag));
      const merged = [...remaining];
      for (const tag of adds) {
        if (!merged.includes(tag)) merged.push(tag);
      }
      const changed =
        merged.length !== skill.tags.length ||
        merged.some((tag, i) => tag !== skill.tags[i]);
      if (!changed) continue;
      try {
        await api.setSkillTags(skill.id, merged);
        updated++;
      } catch {
        failed++;
      }
    }
    if (updated > 0) {
      toast.success(t("mySkills.batchTagsUpdated", { count: updated }));
    }
    if (failed > 0) {
      toast.error(t("mySkills.batchTagsFailed", { count: failed }));
    }
    await refreshManagedSkills();
    await refreshAllTags();
  };

  const handleBatchTogglePreset = async () => {
    if (!viewedPreset || batchToggling) return;
    const enabling = anyDisabled;
    let count = 0;
    let failed = 0;
    setBatchToggling(true);
    try {
      for (const skill of togglableSelectedSkills) {
        try {
          if (enabling) {
            await api.addSkillToPreset(skill.id, viewedPreset.id);
          } else {
            await api.removeSkillFromPreset(skill.id, viewedPreset.id);
          }
          count++;
        } catch {
          failed++;
          // continue with remaining
        }
      }
      if (count > 0) {
        toast.success(enabling
          ? t("mySkills.batchEnabled", { count })
          : t("mySkills.batchDisabled", { count }));
      }
      if (failed > 0) {
        toast.error(t("mySkills.batchToggleFailed", { count: failed }));
      }
      await Promise.all([refreshManagedSkills(), refreshPresets()]);
    } finally {
      setBatchToggling(false);
    }
  };

  const handleBatchSyncAgents = async (agentKeys: string[]) => {
    await deployMissing(
      skills.filter((s) => selectedIds.has(s.id)),
      tools.filter((tool) => agentKeys.includes(tool.key)),
      t
    );
    await Promise.all([refreshManagedSkills(), refreshTools()]);
  };

  const runBatchUpdate = async (targets: ManagedSkill[]) => {
    if (targets.length === 0) return;

    setBatchUpdating(true);
    try {
      const result = await api.batchUpdateSkills(targets.map((skill) => skill.id));
      if (result.refreshed > 0) {
        toast.success(t("mySkills.batchUpdated", { count: result.refreshed }));
      }
      if (result.source_gone.length > 0) {
        toast.info(t("mySkills.batchSourceGone", { count: result.source_gone.length }));
      }
      if (result.unchanged > 0) {
        toast.info(t("mySkills.batchAlreadyUpToDate", { count: result.unchanged }));
      }
      if (result.held_back_ids.length > 0) {
        setHeldBack({ ids: result.held_back_ids, presetId: pagePresetId });
      }
      warnKeptCopies(t, result.kept_copies);
      if (result.failed.length > 0) {
        toast.error(t("mySkills.batchUpdateFailed", { count: result.failed.length }));
      }
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    } finally {
      await refreshManagedSkills();
      setBatchUpdating(false);
    }
  };

  const handleBatchRefresh = () =>
    runBatchUpdate(skills.filter((skill) => selectedIds.has(skill.id) && canRefresh(skill)));

  const handleUpdateAvailableSkills = () => runBatchUpdate(skills.filter(hasUpdate));

  const handleTogglePreset = async (skill: ManagedSkill) => {
    if (!viewedPreset) return;
    const enabledInPreset = skill.preset_ids.includes(viewedPreset.id);
    setHeldOrder((held) => held ?? presetOrder);
    if (enabledInPreset) {
      await api.removeSkillFromPreset(skill.id, viewedPreset.id);
      toast.success(`${skill.name} ${t("mySkills.disabledInPreset")}`);
    } else {
      await api.addSkillToPreset(skill.id, viewedPreset.id);
      toast.success(`${skill.name} ${t("mySkills.enabledInPreset")}`);
    }
    await Promise.all([refreshManagedSkills(), refreshPresets()]);
  };

  const handleCheckAllUpdates = async () => {
    setCheckingAll(true);
    try {
      await api.checkAllSkillUpdates(true);
      toast.success(t("mySkills.updateActions.checkedAll"));
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    } finally {
      await refreshManagedSkills();
      setCheckingAll(false);
    }
  };

  const handleCheckUpdate = async (skill: ManagedSkill) => {
    setCheckingSkillId(skill.id);
    try {
      await api.checkSkillUpdate(skill.id, true);
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
      await refreshManagedSkills();
    } finally {
      setCheckingSkillId(null);
    }
  };

  const handleRefreshSkill = async (skill: ManagedSkill, approvedRemovals?: string) => {
    setUpdatingSkillId(skill.id);
    try {
      if (skill.source_type === "local" || skill.source_type === "import") {
        const result = await api.reimportLocalSkill(skill.id, approvedRemovals);
        if (result.pending_removals.length > 0) {
          setPendingRemoval({
            skill,
            removals: result.pending_removals,
            approval: result.removal_approval,
          });
          return;
        }
        toast.success(t("mySkills.updateActions.reimported"));
        warnKeptCopies(t, result.kept_copies.length > 0 ? [skill.name] : []);
      } else {
        const result = await api.updateSkill(skill.id, approvedRemovals);
        // Nothing was changed: the update would have taken away files the new
        // version does not have. Show them and let the user decide (#256).
        if (result.pending_removals.length > 0) {
          setPendingRemoval({
            skill,
            removals: result.pending_removals,
            approval: result.removal_approval,
          });
          return;
        }
        if (result.skill.update_status === "source_gone") {
          toast.info(t("mySkills.updateStatus.sourceGone"));
        } else if (result.content_changed) {
          toast.success(t("mySkills.updateActions.updated"));
        } else {
          toast.info(t("mySkills.updateActions.alreadyUpToDate"));
        }
        warnKeptCopies(t, result.kept_copies.length > 0 ? [skill.name] : []);
      }
      setHeldBack((held) => ({ ...held, ids: held.ids.filter((id) => id !== skill.id) }));
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
      await refreshManagedSkills();
    } finally {
      setUpdatingSkillId(null);
    }
  };

  const handleRelinkSource = async (
    skill: ManagedSkill,
    presetSource?: string,
    approvedRemovals?: string,
  ) => {
    const selected =
      presetSource ?? (await dialogOpen({ directory: true, multiple: false }));
    if (!selected || Array.isArray(selected)) return;

    setUpdatingSkillId(skill.id);
    try {
      const result = await api.relinkLocalSkillSource(
        skill.id,
        selected,
        approvedRemovals,
      );
      if (result.pending_removals.length > 0) {
        setPendingRemoval({
          skill,
          removals: result.pending_removals,
          approval: result.removal_approval,
          relinkSource: selected,
        });
        return;
      }
      toast.success(t("mySkills.updateActions.relinked"));
      warnKeptCopies(t, result.kept_copies.length > 0 ? [skill.name] : []);
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
      await refreshManagedSkills();
    } finally {
      setUpdatingSkillId(null);
    }
  };

  const handleDetachSource = async (skill: ManagedSkill) => {
    setUpdatingSkillId(skill.id);
    try {
      await api.detachLocalSkillSource(skill.id);
      toast.success(t("mySkills.updateActions.detachedSource"));
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
      await refreshManagedSkills();
    } finally {
      setUpdatingSkillId(null);
    }
  };

  /** Resolves true when the tag was added. */
  const handleAddTag = async (skill: ManagedSkill, inputValue?: string): Promise<boolean> => {
    const trimmed = (inputValue ?? tagInput).trim();
    if (!trimmed || skill.tags.includes(trimmed)) {
      setTagInput("");
      return false;
    }
    try {
      await api.setSkillTags(skill.id, [...skill.tags, trimmed]);
      toast.success(t("mySkills.tags.tagAdded"));
      setTagEditSkillId(null);
      setTagInput("");
      await refreshManagedSkills();
      return true;
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
      return false;
    }
  };

  /** Persist the local note. Note lives only in skill_notes, never in SKILL.md. */
  const handleSaveNote = async (skill: ManagedSkill, rawValue: string) => {
    const value = rawValue.trim();
    setNoteEditSkillId(null);
    setNoteInput("");
    if (value === (skill.note ?? "")) return;
    try {
      await api.setSkillNote(skill.id, value);
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    }
  };

  const handleRemoveTag = async (skill: ManagedSkill, tagToRemove: string) => {
    try {
      await api.setSkillTags(skill.id, skill.tags.filter((t) => t !== tagToRemove));
      toast.success(t("mySkills.tags.tagsUpdated"));
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    }
  };

  // Replace `oldTag` with `newTag` in the active filter set so the current
  // filtering survives a rename/delete.
  const replaceTagInFilters = (oldTag: string, newTag?: string) =>
    setTagFilters((prev) => {
      if (!prev.has(oldTag)) return prev;
      const next = new Set(prev);
      next.delete(oldTag);
      if (newTag) next.add(newTag);
      return next;
    });

  // Throws on failure so the rename dialog stays open (it only closes after a
  // resolved onRename), matching how RenamePresetDialog behaves.
  const handleRenameTag = async (newName: string) => {
    const oldName = tagToRename;
    if (oldName === null) return;
    const trimmed = newName.trim();
    if (!trimmed || trimmed === oldName) return;
    try {
      await api.renameTag(oldName, trimmed);
      replaceTagInFilters(oldName, trimmed);
      toast.success(t("mySkills.tags.tagRenamed"));
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
      throw error;
    }
  };

  const handleDeleteTag = async () => {
    const tag = tagToDelete;
    if (tag === null) return;
    try {
      await api.deleteTag(tag);
      replaceTagInFilters(tag);
      toast.success(t("mySkills.tags.tagDeleted"));
      await refreshManagedSkills();
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    }
  };

  type GitToolbarMode =
    | "loading"
    | "uninitialized"
    | "needs_remote"
    | "needs_fix"
    | "up_to_date"
    | "pending_changes";

  const getGitToolbarMode = (): GitToolbarMode => {
    if (!gitStatus) return "loading";
    if (!gitStatus.is_repo) return "uninitialized";
    if (!gitStatus.remote_url && !gitRemoteConfig) return "needs_remote";
    if (
      gitStatus.upstream_health === "unrelated_histories"
      || gitStatus.upstream_health === "detached"
    ) {
      return "needs_fix";
    }
    // First-push case: remote is set but upstream tracking is not yet established.
    // Treat as a normal pending sync — the push path will set upstream automatically.
    if (gitStatus.upstream_health === "no_upstream") {
      return "pending_changes";
    }
    if (gitStatus.has_changes || gitStatus.ahead > 0 || gitStatus.behind > 0) {
      return "pending_changes";
    }
    return "up_to_date";
  };

  const getGitStatusMeta = (mode: GitToolbarMode) => {
    if (mode === "loading") {
      return {
        icon: Loader2,
        label: t("backup.status.loading"),
        className: "text-muted",
        iconClassName: "animate-spin",
      };
    }
    if (mode === "uninitialized" || mode === "needs_remote") {
      return {
        icon: GitBranch,
        label: t("backup.status.notConnected"),
        className: "text-muted",
        iconClassName: "",
      };
    }
    if (mode === "needs_fix") {
      return {
        icon: Wrench,
        label: t("backup.status.needsFix"),
        className: "text-red-500",
        iconClassName: "",
      };
    }
    if (mode === "pending_changes") {
      return {
        icon: ArrowUpCircle,
        label: t("backup.status.pending"),
        className: "text-amber-600 dark:text-amber-400",
        iconClassName: "",
      };
    }
    return {
      icon: CheckCircle2,
      label: t("backup.status.synced"),
      className: "text-muted",
      iconClassName: "",
    };
  };

  const sourceIcon = (type: string) => {
    switch (type) {
      case "git":
      case "skillssh":
        return <Github className="h-3 w-3" />;
      case "local":
      case "import":
        return <HardDrive className="h-3 w-3" />;
      default:
        return <Globe className="h-3 w-3" />;
    }
  };

  const anyRefreshableSelected = useMemo(
    () => skills.some((skill) => selectedIds.has(skill.id) && canRefresh(skill)),
    [skills, selectedIds]
  );
  const availableUpdateCount = useMemo(
    () => skills.filter(hasUpdate).length,
    [skills]
  );
  const refreshableSelectedCount = useMemo(
    () => skills.filter((skill) => selectedIds.has(skill.id) && canRefresh(skill)).length,
    [skills, selectedIds]
  );
  /**
   * Only the selected skills the toggle would actually change — a mixed selection
   * enables the ones that are off, so the button must not count the rest.
   */
  const togglableSelectedSkills = useMemo(() => {
    if (!viewedPreset) return [];
    const enabling = anyDisabled;
    return skills.filter((skill) => {
      if (!selectedIds.has(skill.id)) return false;
      return skill.preset_ids.includes(viewedPreset.id) !== enabling;
    });
  }, [skills, selectedIds, viewedPreset, anyDisabled]);

  const agentsOf = (skill: ManagedSkill): AgentDot[] =>
    tools
      .filter((tool) => tool.installed && tool.enabled)
      .map((tool) => ({
        key: tool.key,
        displayName: tool.display_name,
        deployed: isDeployedTo(skill, tool.key),
      }));

  const sourceTypeLabel = (skill: ManagedSkill) =>
    skill.source_type === "skillssh" ? "skills.sh" : skill.source_type;

  const refreshLabel = (skill: ManagedSkill) =>
    skill.source_type === "local" || skill.source_type === "import"
      ? t("mySkills.updateActions.reimport")
      : t("mySkills.updateActions.update");

  // The "…" menu of a grid card, a list row and the detail sheet: one list so
  // the three cannot drift apart.
  const skillMenuActions = (skill: ManagedSkill): CardAction[] => [
    {
      key: "check",
      label: t("mySkills.updateActions.check"),
      icon: <RefreshCw className={cn("h-3.5 w-3.5", checkingSkillId === skill.id && "animate-spin")} />,
      disabled: checkingSkillId === skill.id,
      onSelect: () => handleCheckUpdate(skill),
    },
    ...(canRefresh(skill)
      ? [{
          key: "refresh",
          label: refreshLabel(skill),
          icon: <RotateCcw className={cn("h-3.5 w-3.5", updatingSkillId === skill.id && "animate-spin")} />,
          disabled: updatingSkillId === skill.id,
          onSelect: () => handleRefreshSkill(skill),
        }]
      : []),
    {
      key: "delete",
      label: t("common.delete"),
      icon: <Trash2 className="h-3.5 w-3.5" />,
      danger: true,
      onSelect: () => setSkillToDelete(skill),
    },
  ];

  /** For the menu of a card or a row; the detail sheet has a field for it. */
  const noteAction = (skill: ManagedSkill): CardAction => ({
    key: "note",
    label: skill.note ? t("mySkills.editNote") : t("mySkills.notePlaceholder"),
    icon: <Pencil className="h-3.5 w-3.5" />,
    onSelect: () => { setNoteEditSkillId(skill.id); setNoteInput(skill.note ?? ""); },
  });

  const noteEditor = (skill: ManagedSkill, className?: string) => (
    <SkillNoteEditor
      className={className}
      note={skill.note ?? ""}
      placeholder={t("mySkills.notePlaceholder")}
      editing={noteEditSkillId === skill.id}
      value={noteInput}
      onValueChange={setNoteInput}
      onStartEditing={() => { setNoteEditSkillId(skill.id); setNoteInput(skill.note ?? ""); }}
      onStopEditing={() => { setNoteEditSkillId(null); setNoteInput(""); }}
      onCommit={(value) => { void handleSaveNote(skill, value); }}
    />
  );

  const statusBadge = (skill: ManagedSkill) => {
    if (skill.update_status === "update_available") {
      return {
        label: t("mySkills.updateStatus.available"),
        className: "bg-amber-500/12 text-amber-600 dark:text-amber-400",
      };
    }
    if (skill.update_status === "source_gone") {
      return {
        label: t("mySkills.updateStatus.sourceGone"),
        className: "bg-surface-active text-muted",
      };
    }
    if (skill.update_status === "source_missing") {
      return {
        label: t("mySkills.updateStatus.sourceMissing"),
        className: "bg-red-500/10 text-red-600 dark:text-red-300",
      };
    }
    if (skill.update_status === "error") {
      return {
        label: t("mySkills.updateStatus.error"),
        className: "bg-red-500/10 text-red-600 dark:text-red-300",
      };
    }
    return null;
  };

  // While selecting, a click anywhere on the card selects it, so the pill keeps
  // its place but only tells.
  const updatePill = (skill: ManagedSkill) => {
    const look = "inline-flex shrink-0 items-center gap-1 rounded-full bg-amber-500/12 px-2 py-0.5 text-[11px] font-medium text-amber-600 dark:text-amber-400";
    if (isMultiSelect) {
      return <span className={look}>{t("mySkills.updateStatus.available")}</span>;
    }
    return (
      <button
        onClick={(e) => { e.stopPropagation(); handleRefreshSkill(skill); }}
        disabled={updatingSkillId === skill.id}
        className={cn(look, "outline-none transition-colors hover:bg-amber-500/20 disabled:opacity-50")}
        title={refreshLabel(skill)}
      >
        <RotateCcw className={cn("h-2.5 w-2.5", updatingSkillId === skill.id && "animate-spin")} />
        {t("mySkills.updateActions.update")}
      </button>
    );
  };

  const PresetIcon = viewedPreset && getPresetIconOption(viewedPreset).icon;

  return (
    <div className="app-page">
      <div className="app-page-header pr-2 pb-1 flex items-center justify-between gap-3">
        <div className="min-w-0">
          <h1 className="app-page-title flex items-center gap-2">
            {PresetIcon && <PresetIcon className="h-5 w-5 shrink-0 text-accent" />}
            <span className="truncate">{viewedPreset ? viewedPreset.name : t("mySkills.title")}</span>
            <span className="app-badge">
              {viewedPreset ? viewedPreset.skill_count : skills.length}
            </span>
            {hasActiveFilters && (
              <button
                type="button"
                onClick={clearFilters}
                className="shrink-0 rounded-md px-1.5 py-0.5 text-[12px] font-medium tracking-normal tabular-nums text-accent-light transition-colors hover:bg-accent-bg"
              >
                {t("mySkills.shownOf", { shown: filtered.length, total: skills.length })}
                {" · "}
                {t("mySkills.clearFilters")}
              </button>
            )}
          </h1>
          {viewedPreset && (
            <p className="app-page-subtitle">
              {viewedPreset.description || t("mySkills.presetHint")}
            </p>
          )}
        </div>
        {viewedPreset && (
          <button
            type="button"
            onClick={() => setPresetToAdd(viewedPreset)}
            disabled={viewedPreset.skill_count === 0 || addingPresetId !== null}
            className="app-toolbar-button app-toolbar-button-primary disabled:cursor-not-allowed disabled:opacity-50"
          >
            {addingPresetId
              ? <Loader2 className="h-3.5 w-3.5 animate-spin" />
              : <Plus className="h-3.5 w-3.5" />}
            {t("presetActions.addToAgents")}
          </button>
        )}
      </div>

      {!viewedPreset && (
        <>
          <AgentControlSetupCard />
          <NewRepoSkillsNotice library={skills} />
        </>
      )}

      <div className="app-toolbar">
        <div className="flex flex-1 items-center gap-3">
          <div className="relative w-full min-w-[150px] max-w-[280px]">
            <Search className="absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted" />
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t("mySkills.searchPlaceholder")}
              className="app-input w-full px-9 font-medium"
              autoCapitalize="none"
              autoCorrect="off"
              spellCheck={false}
            />
            {search && (
              <button
                type="button"
                onClick={() => setSearch("")}
                title={t("mySkills.clearSearch")}
                aria-label={t("mySkills.clearSearch")}
                className="absolute right-2 top-1/2 -translate-y-1/2 rounded-md p-1 text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            )}
          </div>
          <FilterMenu
            skills={skills}
            channels={channelFilters}
            sources={sourceSelection}
            onChange={(channels, sources) => {
              setChannelFilters(channels);
              setSourceSelection(sources);
            }}
          />

          {viewedPreset && (
            <div className="app-segmented app-toolbar-segmented shrink-0">
              {(["all", "enabled", "available"] as const).map((mode) => (
                <button
                  key={mode}
                  onClick={() => setFilterMode(mode)}
                  className={cn(
                    "app-segmented-button",
                    filterMode === mode && "app-segmented-button-active"
                  )}
                >
                  {t(`mySkills.filters.${mode}`)}
                </button>
              ))}
            </div>
          )}
        </div>

        {/* Keep all library actions in one toolbar so they wrap together. */}
        <div className="flex items-center gap-3">
          <div className="app-segmented app-toolbar-segmented shrink-0">
            {!viewedPreset && (
              <>
                {(() => {
                  const mode = getGitToolbarMode();
                  const meta = getGitStatusMeta(mode);
                  const Icon = meta.icon;
                  return (
                    <button
                      type="button"
                      onClick={() => navigate("/backup")}
                      className={cn(
                        "inline-flex items-center gap-1 rounded-md px-3 py-2 text-[13px] font-medium transition-colors hover:bg-surface-hover hover:text-secondary",
                        meta.className
                      )}
                      title={t("sidebar.backup")}
                    >
                      <Icon className={cn("h-3.5 w-3.5", meta.iconClassName)} />
                      {meta.label}
                    </button>
                  );
                })()}
                <button
                  onClick={handleCheckAllUpdates}
                  disabled={checkingAll}
                  className="ml-2 mr-2 inline-flex items-center gap-1 rounded-md border-l border-border-subtle pl-4 pr-3 py-2 text-[13px] font-medium text-muted transition-colors hover:bg-surface-hover hover:text-secondary disabled:opacity-50"
                >
                  <RefreshCw className={cn("h-3.5 w-3.5", checkingAll && "animate-spin")} />
                  {t("mySkills.updateActions.checkAll")}
                </button>
                <button
                  onClick={handleUpdateAvailableSkills}
                  disabled={batchUpdating || availableUpdateCount === 0}
                  className="mr-2 inline-flex items-center gap-1 rounded-md px-3 py-2 text-[13px] font-medium text-accent-light transition-colors hover:bg-accent-bg disabled:opacity-50"
                >
                  <RotateCcw className={cn("h-3.5 w-3.5", batchUpdating && "animate-spin")} />
                  {t("mySkills.updateActions.updateAvailable", { count: availableUpdateCount })}
                </button>
                <span aria-hidden="true" className="mx-1 h-5 w-px shrink-0 self-center bg-border-subtle" />
              </>
            )}
            <button
              onClick={() => setViewMode("grid")}
              className={cn(
                "rounded-md p-2 transition-colors outline-none",
                viewMode === "grid" ? "bg-surface-active text-secondary" : "text-muted hover:text-tertiary"
              )}
            >
              <LayoutGrid className="h-4 w-4" />
            </button>
            <button
              onClick={() => setViewMode("list")}
              className={cn(
                "rounded-md p-2 transition-colors outline-none",
                viewMode === "list" ? "bg-surface-active text-secondary" : "text-muted hover:text-tertiary"
              )}
            >
              <List className="h-4 w-4" />
            </button>
            <button
              onClick={() => setGroupBySource(!groupBySource)}
              aria-pressed={groupBySource}
              className={cn(
                "rounded-md p-2 transition-colors outline-none",
                groupBySource ? "bg-surface-active text-secondary" : "text-muted hover:text-tertiary"
              )}
              title={t("mySkills.groupBySource")}
              aria-label={t("mySkills.groupBySource")}
            >
              <FolderTree className="h-4 w-4" />
            </button>

            {/* Selection can stay active in either view. */}
            <span aria-hidden="true" className="mx-1 h-5 w-px shrink-0 self-center bg-border-subtle" />
            <button
              type="button"
              aria-pressed={isMultiSelect}
              onClick={() => isMultiSelect ? exitMultiSelect() : setIsMultiSelect(true)}
              className={cn(
                "app-segmented-button inline-flex items-center gap-1.5 hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-border",
                isMultiSelect && "app-segmented-button-active hover:bg-surface-active hover:text-secondary"
              )}
            >
              <SquareCheck className="h-4 w-4" />
              {isMultiSelect ? t("mySkills.cancelSelect") : t("mySkills.selectMode")}
            </button>
          </div>
        </div>
      </div>

      {(availableUpdateCount > 0 || updatesOnly || allTags.length > 0) && (
        <div className="-mb-3 -mt-2 flex items-start gap-1.5 px-1">
          {/* Stays while it is on: updating the last one must not strand the filter. */}
          {(availableUpdateCount > 0 || updatesOnly) && (
            <button
              type="button"
              aria-pressed={updatesOnly}
              onClick={() => setUpdatesOnly(!updatesOnly)}
              className={cn(
                "mt-px shrink-0 rounded-full px-2.5 py-0.5 text-[12px] font-medium tabular-nums transition-colors",
                updatesOnly
                  ? "bg-accent text-white dark:bg-accent dark:text-white"
                  : "bg-surface-hover text-muted hover:text-secondary"
              )}
            >
              {t("mySkills.updatesOnly", { count: availableUpdateCount })}
            </button>
          )}
          {allTags.length > 0 && (
            <TagFilterPills
              tags={allTags}
              selected={tagFilters}
              onToggle={(tag) => setTagFilters(toggleFilter(tagFilters, tag))}
              onClear={() => setTagFilters(new Set())}
              hasUntagged={hasUntaggedSkill}
              onTagContextMenu={(tag, event) =>
                setTagMenu({
                  tag,
                  x: Math.min(event.clientX, window.innerWidth - 160),
                  y: Math.min(event.clientY, window.innerHeight - 90),
                })
              }
            />
          )}
        </div>
      )}

      {isMultiSelect && (
        <MultiSelectToolbar
          selectedCount={selectedIds.size}
          isAllSelected={isAllSelected}
          actions={[
            ...(viewedPreset && togglableSelectedSkills.length > 0
              ? [{
                  key: "toggle",
                  tone: "primary" as const,
                  label: anyDisabled
                    ? t("mySkills.batchEnable", { count: togglableSelectedSkills.length })
                    : t("mySkills.batchDisable", { count: togglableSelectedSkills.length }),
                  icon: anyDisabled
                    ? <CheckCircle2 className="h-3.5 w-3.5" />
                    : <Circle className="h-3.5 w-3.5" />,
                  busy: batchToggling,
                  onSelect: handleBatchTogglePreset,
                }]
              : []),
            ...(anyRefreshableSelected
              ? [{
                  key: "update",
                  label: t("mySkills.batchUpdate", { count: refreshableSelectedCount }),
                  icon: <RotateCcw className="h-3.5 w-3.5" />,
                  busy: batchUpdating,
                  onSelect: handleBatchRefresh,
                }]
              : []),
            {
              key: "sync",
              label: t("mySkills.batchSyncAgents", { count: selectedIds.size }),
              icon: <Share2 className="h-3.5 w-3.5" />,
              onSelect: () => setBatchSyncDialogOpen(true),
            },
            {
              key: "tags",
              label: t("mySkills.batchEditTags", { count: selectedIds.size }),
              icon: <Tag className="h-3.5 w-3.5" />,
              onSelect: () => setBatchTagDialogOpen(true),
            },
          ]}
          overflowActions={[
            {
              key: "delete",
              tone: "danger" as const,
              label: t("mySkills.deleteSelected", { count: selectedIds.size }),
              icon: <Trash2 className="h-3.5 w-3.5" />,
              onSelect: () => setBatchDeleteConfirm(true),
            },
          ]}
          labels={{
            hint: t("mySkills.selectHint"),
            selected: t("mySkills.selectedCount", { count: selectedIds.size }),
            hiddenSelected: hiddenTexts.toolbarNote,
            selectAll: t("mySkills.selectAll"),
            deselectAll: t("mySkills.deselectAll"),
            cancel: t("common.cancel"),
            more: t("mySkills.moreActions"),
          }}
          onSelectAll={handleSelectAll}
          onCancel={exitMultiSelect}
        />
      )}

      {filtered.length === 0 ? (
        <div className="flex flex-1 flex-col items-center justify-center pb-20 text-center">
          <Layers className="mb-4 h-12 w-12 text-faint" />
          <h3 className="mb-1.5 text-[14px] font-semibold text-tertiary">{t("mySkills.noSkills")}</h3>
          <p className="text-[13px] text-muted">
            {skills.length === 0 ? t("mySkills.addFirst") : t("mySkills.noMatch")}
          </p>
          {skills.length === 0 && (
            <div className="mt-4 flex gap-3">
              <button onClick={() => navigate("/install?tab=local")} className="app-button-primary">
                <Download className="h-4 w-4" />
                {t("mySkills.scanImport")}
              </button>
              <button onClick={() => navigate("/install")} className="app-button-secondary">
                <Plus className="h-4 w-4 text-tertiary" />
                {t("mySkills.installNew")}
              </button>
            </div>
          )}
          {hasActiveFilters && (
            <button onClick={clearFilters} className="app-button-secondary mt-4">
              {t("mySkills.clearFilters")}
            </button>
          )}
        </div>
      ) : (
        <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={handleDragEnd}>
          <SortableContext
            items={filtered.map((s) => s.id)}
            strategy={viewMode === "grid" ? rectSortingStrategy : verticalListSortingStrategy}
          >
          <div
            className={cn(
              "pb-8",
              viewMode === "grid"
                ? "grid grid-cols-2 gap-3 lg:grid-cols-3"
                : "flex flex-col gap-0.5"
            )}
          >
          {sourceRows.map((row) => {
            if (row.kind === "group") {
              const label = row.group.label || t("mySkills.filterMenu.unknownSource");
              const header = (
                <>
                  {row.expanded ? (
                    <ChevronDown className="h-3.5 w-3.5 shrink-0" />
                  ) : (
                    <ChevronRight className="h-3.5 w-3.5 shrink-0" />
                  )}
                  <span className="truncate">{label}</span>
                  <span className="shrink-0 text-[11px] font-medium text-faint">
                    {row.group.count}
                  </span>
                </>
              );
              const layout = cn(
                "flex items-center gap-1.5 rounded-md px-1 py-1.5 text-left text-[12px] font-semibold text-muted",
                viewMode === "grid" && "col-span-full"
              );

              // A search forces every source open, so folding is not available
              // and a toggle would be a button that cannot do anything. It is a
              // plain row until the query is cleared.
              if (!row.collapsible) {
                return (
                  <div key={`group-${row.group.key}`} className={layout}>
                    {header}
                  </div>
                );
              }

              return (
                <button
                  key={`group-${row.group.key}`}
                  onClick={() =>
                    setGroupOpen((prev) => ({ ...prev, [row.group.key]: !row.expanded }))
                  }
                  aria-expanded={row.expanded}
                  className={cn(layout, "transition-colors hover:bg-surface-hover hover:text-secondary")}
                >
                  {header}
                </button>
              );
            }

            const skill = row.skill;
            const enabledInPreset = viewedPreset
              ? skill.preset_ids.includes(viewedPreset.id)
              : false;
            // The library shows whether a skill is deployed globally, a preset's
            // page whether it is part of the preset.
            const lit = viewedPreset ? enabledInPreset : skill.targets.length > 0;
            const dotTitle = t(
              viewedPreset
                ? enabledInPreset ? "mySkills.enabledButton" : "mySkills.notInPreset"
                : lit ? "mySkills.deployed" : "mySkills.notDeployed"
            );
            const presetNames = presets
              .filter((preset) => skill.preset_ids.includes(preset.id))
              .map((preset) => preset.name)
              .join(", ");
            const badge = statusBadge(skill);
            const hasUpdate =
              skill.update_status === "update_available" && canRefresh(skill);
            const isMissingLocalSource =
              skill.update_status === "source_missing"
              && (skill.source_type === "local" || skill.source_type === "import");
            const displayName = skillDisplayNames.get(skill.id) || skill.name;

            if (viewMode === "grid") {
              return (
                <SortableSkillItem
                  key={skill.id}
                  id={skill.id}
                  disabled={!canDrag}
                  className={
                    [tagEditSkillId, menuSkillId, agentsMenuSkillId].includes(skill.id)
                      ? "relative z-30"
                      : undefined
                  }
                  handleTitle={t("mySkills.dragToReorder")}
                  handleClassName="absolute inset-0 flex cursor-grab items-center justify-center rounded-md text-faint opacity-0 transition-opacity hover:text-muted group-hover:opacity-100 focus:opacity-100 active:cursor-grabbing"
                >
                {(dragHandle) => (
                <div
                  className={cn(
                    "app-panel group relative flex h-full cursor-pointer flex-col shadow-card transition-all hover:-translate-y-px hover:border-border hover:shadow-card-hover",
                    isMultiSelect && selectedIds.has(skill.id) && "ring-1 ring-accent border-accent/40"
                  )}
                  onClick={() =>
                    isMultiSelect ? toggleSelect(skill.id) : openSkillDetailById(skill.id)
                  }
                >
                  {deletingIds.has(skill.id) && (
                    <div className="absolute inset-0 z-20 flex items-center justify-center rounded-xl bg-surface/70 backdrop-blur-[1px]">
                      <Loader2 className="h-5 w-5 animate-spin text-muted" />
                    </div>
                  )}

                  <div className="flex items-center gap-2.5 px-3.5 pt-3 pb-1.5">
                    {/* Fixed-width slot: status dot / drag handle on hover / checkbox in multi-select */}
                    <div className="relative flex h-4 w-4 shrink-0 items-center justify-center">
                      {isMultiSelect ? (
                        selectedIds.has(skill.id)
                          ? <SquareCheck className="h-3.5 w-3.5 text-accent" />
                          : <Square className="h-3.5 w-3.5 text-faint" />
                      ) : (
                        <>
                          <span
                            className={cn(
                              "h-2 w-2 rounded-full transition-opacity",
                              canDrag && "group-hover:opacity-0",
                              lit
                                ? "bg-accent-light shadow-[0_0_0_3px_var(--color-accent-bg)]"
                                : "bg-surface-active"
                            )}
                            title={dotTitle}
                          />
                          {dragHandle}
                        </>
                      )}
                    </div>
                    <h3
                      className="flex-1 truncate text-[14px] font-semibold text-primary group-hover:text-accent-light"
                      title={displayName}
                    >
                      {displayName}
                    </h3>
                    {hasUpdate && updatePill(skill)}
                    {!isMultiSelect && (
                      <>
                        <CardActionMenu
                          label={t("mySkills.moreActions")}
                          onOpenChange={(open) => setMenuSkillId(open ? skill.id : null)}
                          className={cn(
                            "transition-opacity",
                            menuSkillId === skill.id
                              ? "opacity-100"
                              : "opacity-0 group-hover:opacity-100"
                          )}
                          actions={[noteAction(skill), ...skillMenuActions(skill)]}
                        />
                        {viewedPreset && (
                          <ToggleSwitch
                            checked={enabledInPreset}
                            onChange={() => handleTogglePreset(skill)}
                            title={enabledInPreset ? t("mySkills.enabledButton") : t("mySkills.enable")}
                          />
                        )}
                      </>
                    )}
                  </div>

                  <div className="px-3.5 pb-3">
                    <p className="line-clamp-2 text-[13px] leading-[18px] text-muted">
                      {skill.description || "—"}
                    </p>
                    {(skill.note || noteEditSkillId === skill.id) && noteEditor(skill)}
                    {((badge && !hasUpdate) || conflictIds.has(skill.id)) && (
                      <div className="mt-2 flex flex-wrap items-center gap-1.5">
                        {conflictIds.has(skill.id) && (
                          <button
                            onClick={(e) => { e.stopPropagation(); navigate("/backup"); }}
                            className="rounded-full bg-amber-500/12 px-2 py-0.5 text-[13px] font-medium text-amber-600 transition-colors hover:bg-amber-500/20 dark:text-amber-400"
                            title={t("mySkills.needsAttentionHint")}
                          >
                            {t("mySkills.needsAttention")}
                          </button>
                        )}
                        {badge && !hasUpdate && (
                          <span
                            className={cn(
                              "rounded-full px-2 py-0.5 text-[13px] font-medium",
                              badge.className
                            )}
                          >
                            {badge.label}
                          </span>
                        )}
                        {isMissingLocalSource && (
                          <>
                            <button
                              onClick={(e) => { e.stopPropagation(); handleRelinkSource(skill); }}
                              disabled={updatingSkillId === skill.id}
                              className="rounded-full border border-border-subtle px-2 py-0.5 text-[12px] font-medium text-secondary transition-colors hover:bg-surface-hover disabled:opacity-50"
                            >
                              {t("mySkills.updateActions.relink")}
                            </button>
                            <button
                              onClick={(e) => { e.stopPropagation(); handleDetachSource(skill); }}
                              disabled={updatingSkillId === skill.id}
                              className="rounded-full border border-border-subtle px-2 py-0.5 text-[12px] font-medium text-muted transition-colors hover:bg-surface-hover hover:text-secondary disabled:opacity-50"
                            >
                              {t("mySkills.updateActions.detachSource")}
                            </button>
                          </>
                        )}
                      </div>
                    )}
                    <SkillTagEditor
                      className="mt-2"
                      tags={skill.tags}
                      allTags={allTags}
                      editing={tagEditSkillId === skill.id}
                      value={tagInput}
                      onValueChange={setTagInput}
                      onStartEditing={() => { setTagEditSkillId(skill.id); setTagInput(""); }}
                      onStopEditing={() => { setTagEditSkillId(null); setTagInput(""); }}
                      onAdd={(tag) => { void handleAddTag(skill, tag); }}
                      onRemove={(tag) => { void handleRemoveTag(skill, tag); }}
                      addButtonClassName="opacity-0 group-hover:opacity-100"
                    />
                  </div>

                  <div className="mt-auto flex items-center justify-between gap-2 border-t border-border-faint px-3.5 py-2.5">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <span className="inline-flex shrink-0 items-center gap-1 text-[12px] text-muted">
                        {sourceIcon(skill.source_type)}
                        {sourceTypeLabel(skill)}
                      </span>
                      {presetNames && (
                        <>
                          <span className="text-faint">·</span>
                          <span
                            className="truncate text-[12px] font-medium text-amber-600 dark:text-amber-400/80"
                            title={presetNames}
                          >
                            {presetNames}
                          </span>
                        </>
                      )}
                    </div>
                    <AgentDots
                      className="shrink-0"
                      agents={agentsOf(skill)}
                      limit={6}
                      onToggle={
                        isMultiSelect
                          ? undefined
                          : (tool, enabled) => handleToggleSkillTarget(skill, tool, enabled)
                      }
                      pendingKey={togglingTarget?.skillId === skill.id ? togglingTarget.tool : null}
                      covered={removalDialog !== null}
                      onOpenChange={(open) => setAgentsMenuSkillId(open ? skill.id : null)}
                    />
                  </div>
                </div>
                )}
                </SortableSkillItem>
              );
            }

            return (
              <SortableSkillItem
                key={skill.id}
                id={skill.id}
                disabled={!canDrag}
                className={[menuSkillId, agentsMenuSkillId].includes(skill.id) ? "relative z-30" : undefined}
                handleTitle={t("mySkills.dragToReorder")}
                handleClassName="absolute inset-0 flex cursor-grab items-center justify-center rounded-md text-faint opacity-0 transition-opacity hover:text-muted group-hover:opacity-100 focus:opacity-100 active:cursor-grabbing"
              >
              {(dragHandle) => (
              <div
                className={cn(
                  "app-panel group relative flex cursor-pointer items-center gap-3.5 rounded-xl border-transparent px-3.5 py-3 transition-all hover:border-border hover:bg-surface-hover",
                  isMultiSelect && selectedIds.has(skill.id) && "ring-1 ring-accent border-accent/40"
                )}
                onClick={() =>
                  isMultiSelect ? toggleSelect(skill.id) : openSkillDetailById(skill.id)
                }
              >
                {deletingIds.has(skill.id) && (
                  <div className="absolute inset-0 z-20 flex items-center justify-center rounded-xl bg-surface/70 backdrop-blur-[1px]">
                    <Loader2 className="h-5 w-5 animate-spin text-muted" />
                  </div>
                )}
                {/* Same fixed slot as the grid card: status dot / drag handle / checkbox */}
                <div className="relative flex h-4 w-4 shrink-0 items-center justify-center">
                  {isMultiSelect ? (
                    selectedIds.has(skill.id)
                      ? <SquareCheck className="h-3.5 w-3.5 text-accent" />
                      : <Square className="h-3.5 w-3.5 text-faint" />
                  ) : (
                    <>
                      <span
                        className={cn(
                          "h-2 w-2 rounded-full transition-opacity",
                          canDrag && "group-hover:opacity-0",
                          lit
                            ? "bg-accent-light shadow-[0_0_0_3px_var(--color-accent-bg)]"
                            : "bg-surface-active"
                        )}
                        title={dotTitle}
                      />
                      {dragHandle}
                    </>
                  )}
                </div>

                <h3
                  className="w-[180px] shrink-0 truncate text-[14px] font-semibold text-secondary group-hover:text-primary"
                  title={displayName}
                >
                  {displayName}
                </h3>

                {noteEditSkillId === skill.id ? noteEditor(skill, "-my-1.5 min-w-0 flex-1") : (
                  <p
                    className="min-w-0 flex-1 truncate text-[13px] text-muted"
                    title={skill.note ? skill.description ?? undefined : undefined}
                  >
                    {skill.note || skill.description || "—"}
                  </p>
                )}

                <div className="flex shrink-0 items-center gap-1.5">
                  {skill.tags.map((tag) => (
                    <span
                      key={tag}
                      className={cn(
                        "inline-flex items-center rounded-full px-1.5 py-0.5 text-[11px] font-medium",
                        getTagColor(tag, allTags)
                      )}
                    >
                      {tag}
                    </span>
                  ))}
                </div>

                <div className="flex shrink-0 items-center gap-2.5">
                  {conflictIds.has(skill.id) && (
                    <button
                      onClick={(e) => { e.stopPropagation(); navigate("/backup"); }}
                      className="rounded-full bg-amber-500/12 px-2 py-0.5 text-[12px] font-medium text-amber-600 transition-colors hover:bg-amber-500/20 dark:text-amber-400"
                      title={t("mySkills.needsAttentionHint")}
                    >
                      {t("mySkills.needsAttention")}
                    </button>
                  )}
                  {hasUpdate ? updatePill(skill) : badge && (
                    <span
                      className={cn(
                        "rounded-full px-2 py-0.5 text-[12px] font-medium",
                        badge.className
                      )}
                    >
                      {badge.label}
                    </span>
                  )}
                  <AgentDots
                    agents={agentsOf(skill)}
                    limit={6}
                    size="sm"
                    onToggle={
                      isMultiSelect
                        ? undefined
                        : (tool, enabled) => handleToggleSkillTarget(skill, tool, enabled)
                    }
                    pendingKey={togglingTarget?.skillId === skill.id ? togglingTarget.tool : null}
                    covered={removalDialog !== null}
                    onOpenChange={(open) => setAgentsMenuSkillId(open ? skill.id : null)}
                  />
                  <span className="inline-flex items-center gap-1 text-[13px] text-muted">
                    {sourceIcon(skill.source_type)}
                    {sourceTypeLabel(skill)}
                  </span>
                  {presetNames && (
                    <span
                      className="max-w-[160px] truncate text-[13px] font-medium text-amber-600 dark:text-amber-400/80"
                      title={presetNames}
                    >
                      {presetNames}
                    </span>
                  )}
                </div>

                {isMissingLocalSource && !isMultiSelect && (
                  <div className="flex shrink-0 items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100">
                    <button
                      onClick={(e) => { e.stopPropagation(); handleRelinkSource(skill); }}
                      disabled={updatingSkillId === skill.id}
                      className="rounded-md px-2 py-0.5 text-[13px] font-medium text-secondary transition-colors hover:bg-surface-hover disabled:opacity-50"
                    >
                      {t("mySkills.updateActions.relink")}
                    </button>
                    <button
                      onClick={(e) => { e.stopPropagation(); handleDetachSource(skill); }}
                      disabled={updatingSkillId === skill.id}
                      className="rounded-md px-2 py-0.5 text-[13px] font-medium text-muted transition-colors hover:bg-surface-hover hover:text-secondary disabled:opacity-50"
                    >
                      {t("mySkills.updateActions.detachSource")}
                    </button>
                  </div>
                )}

                {!isMultiSelect && (
                  <div className="flex shrink-0 items-center gap-2">
                    <CardActionMenu
                      label={t("mySkills.moreActions")}
                      onOpenChange={(open) => setMenuSkillId(open ? skill.id : null)}
                      className={cn(
                        "transition-opacity",
                        menuSkillId === skill.id
                          ? "opacity-100"
                          : "opacity-0 group-hover:opacity-100"
                      )}
                      actions={[noteAction(skill), ...skillMenuActions(skill)]}
                    />
                    {viewedPreset && (
                      <ToggleSwitch
                        checked={enabledInPreset}
                        onChange={() => handleTogglePreset(skill)}
                        title={enabledInPreset ? t("mySkills.enabledButton") : t("mySkills.enable")}
                      />
                    )}
                  </div>
                )}
              </div>
              )}
              </SortableSkillItem>
            );
          })}
        </div>
          </SortableContext>
        </DndContext>
      )}

      <SkillDetailPanel
        key={selectedSkill?.id ?? "skill-detail-empty"}
        skill={selectedSkill}
        onClose={closeSkillDetail}
        tools={tools}
        togglingTool={selectedSkill && togglingTarget?.skillId === selectedSkill.id ? togglingTarget.tool : null}
        onToggleTool={selectedSkill ? (toolKey, enabled) => { void handleToggleSkillTarget(selectedSkill, toolKey, enabled); } : undefined}
        projects={projects}
        onProjectsChanged={refreshProjects}
        viewedPresetName={viewedPreset?.name ?? null}
        inViewedPreset={Boolean(viewedPreset && selectedSkill?.preset_ids.includes(viewedPreset.id))}
        onTogglePreset={selectedSkill && viewedPreset ? () => { void handleTogglePreset(selectedSkill); } : undefined}
        menuActions={selectedSkill ? skillMenuActions(selectedSkill) : undefined}
        canRefresh={selectedSkill ? canRefresh(selectedSkill) : false}
        refreshLabel={selectedSkill ? refreshLabel(selectedSkill) : undefined}
        updating={!!selectedSkill && updatingSkillId === selectedSkill.id}
        checking={!!selectedSkill && checkingSkillId === selectedSkill.id}
        onRefresh={selectedSkill ? () => { void handleRefreshSkill(selectedSkill); } : undefined}
        onCheckUpdate={selectedSkill ? () => { void handleCheckUpdate(selectedSkill); } : undefined}
        onRelinkSource={selectedSkill ? () => { void handleRelinkSource(selectedSkill); } : undefined}
        onDetachSource={selectedSkill ? () => { void handleDetachSource(selectedSkill); } : undefined}
        allTags={allTags}
        onAddTag={selectedSkill ? (tag) => handleAddTag(selectedSkill, tag) : undefined}
        onRemoveTag={selectedSkill ? (tag) => { void handleRemoveTag(selectedSkill, tag); } : undefined}
        onSaveNote={selectedSkill ? (value) => { void handleSaveNote(selectedSkill, value); } : undefined}
      />

      {/* Before the confirmation, which opens on top of it. */}
      <HeldBackDialog
        skills={heldBackSkills}
        updatingId={updatingSkillId}
        covered={pendingRemoval !== null}
        onUpdate={(skillId) => {
          const skill = skills.find((s) => s.id === skillId);
          if (skill) void handleRefreshSkill(skill);
        }}
        onClose={() => setHeldBack({ ids: [], presetId: null })}
      />
      <ConfirmDialog
        open={pendingRemoval !== null}
        tone="warning"
        title={t(
          pendingRemovalOverwrites
            ? "mySkills.updateActions.overwriteTitle"
            : "mySkills.updateActions.removalTitle"
        )}
        message={t(
          pendingRemovalOverwrites
            ? "mySkills.updateActions.overwriteMessage"
            : "mySkills.updateActions.removalMessage",
          {
            name: pendingRemoval?.skill.name ?? "",
            count: pendingRemoval?.removals.length ?? 0,
          }
        )}
        // Every path, never a truncated sample: recognising one's own file is
        // the whole point, and it might be the twenty-first.
        details={pendingRemoval?.removals.map((r) =>
          r.kind === "overwritten"
            ? `${r.path}${t("mySkills.updateActions.overwrittenMark")}`
            : r.path
        )}
        confirmLabel={t("mySkills.updateActions.removalConfirm")}
        // Runs after onConfirm too, which brings up a new question when the
        // files changed since this one: only take down the one asked here.
        onClose={() => setPendingRemoval((now) => (now === pendingRemoval ? null : now))}
        onConfirm={async () => {
          const target = pendingRemoval?.skill;
          const approval = pendingRemoval?.approval ?? undefined;
          const relinkSource = pendingRemoval?.relinkSource;
          setPendingRemoval(null);
          if (!target) return;
          if (relinkSource) {
            await handleRelinkSource(target, relinkSource, approval);
          } else {
            await handleRefreshSkill(target, approval);
          }
        }}
      />
      <ConfirmDialog
        open={batchDeleteConfirm}
        message={hiddenTexts.deleteConfirm}
        onClose={() => setBatchDeleteConfirm(false)}
        onConfirm={handleBatchDelete}
      />
      <ConfirmDialog
        open={skillToDelete !== null}
        title={t("mySkills.delete")}
        message={t("mySkills.deleteConfirm", { name: skillToDelete?.name || "" })}
        onClose={() => setSkillToDelete(null)}
        onConfirm={async () => {
          if (skillToDelete) handleDeleteSkill(skillToDelete);
        }}
      />
      <ConfirmDialog
        open={tagToDelete !== null}
        title={t("mySkills.tags.deleteTag")}
        message={t("mySkills.tags.deleteConfirm", { tag: tagToDelete || "" })}
        onClose={() => setTagToDelete(null)}
        onConfirm={handleDeleteTag}
      />
      <TagRenameDialog
        open={tagToRename !== null}
        currentName={tagToRename || ""}
        onClose={() => setTagToRename(null)}
        onRename={handleRenameTag}
      />
      {tagMenu && (
        <>
          {/* Backdrop closes on left- or right-click outside the menu. Explicit
              z-index (z-40/z-50) to avoid the macOS WKWebView stacking bug. */}
          <div
            className="fixed inset-0 z-40"
            onClick={() => setTagMenu(null)}
            onContextMenu={(e) => {
              e.preventDefault();
              setTagMenu(null);
            }}
          />
          <div
            className="fixed z-50 min-w-[140px] overflow-hidden rounded-lg border border-border bg-surface py-1 shadow-2xl"
            style={{ top: tagMenu.y, left: tagMenu.x }}
          >
            <button
              onClick={() => {
                setTagToRename(tagMenu.tag);
                setTagMenu(null);
              }}
              className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[13px] text-secondary hover:bg-surface-hover"
            >
              <Pencil className="h-3.5 w-3.5" />
              {t("mySkills.tags.renameTag")}
            </button>
            <button
              onClick={() => {
                setTagToDelete(tagMenu.tag);
                setTagMenu(null);
              }}
              className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[13px] text-red-600 dark:text-red-400 hover:bg-surface-hover"
            >
              <Trash2 className="h-3.5 w-3.5" />
              {t("mySkills.tags.deleteTag")}
            </button>
          </div>
        </>
      )}
      <BatchTagDialog
        open={batchTagDialogOpen}
        skills={skills.filter((s) => selectedIds.has(s.id))}
        allTags={allTags}
        onClose={() => setBatchTagDialogOpen(false)}
        onApply={handleBatchEditTags}
      />

      <BatchSyncAgentDialog
        open={batchSyncDialogOpen}
        skills={skills.filter((s) => selectedIds.has(s.id))}
        tools={tools}
        onClose={() => setBatchSyncDialogOpen(false)}
        onApply={handleBatchSyncAgents}
      />
      <BatchSyncAgentDialog
        open={presetToAdd !== null}
        skills={skills.filter((s) => presetToAdd && s.preset_ids.includes(presetToAdd.id))}
        tools={tools}
        title={t("presetActions.addToAgentsTitle", { name: presetToAdd?.name })}
        description={t("presetActions.addToAgentsDescription")}
        applyLabel={t("presetActions.add")}
        onClose={() => setPresetToAdd(null)}
        onApply={async (agentKeys) => {
          if (presetToAdd) await addPreset(presetToAdd, () => api.addPresetToAgents(presetToAdd.id, agentKeys));
        }}
      />
      {presetBlockedDialog}
      {removalDialog}
    </div>
  );
}
