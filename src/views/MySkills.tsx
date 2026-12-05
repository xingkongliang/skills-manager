import { useDebouncedRefresh } from "../hooks/useDebouncedRefresh";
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
  Play,
  Share2,
  Tag,
  Trash2,
} from "lucide-react";
import { open as dialogOpen } from "@tauri-apps/plugin-dialog";
import { useLocation, useNavigate, useParams } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { cn } from "../utils";
import { useApp } from "../context/AppContext";
import { useSkillViewMode } from "../hooks/useSkillViewMode";
import { useSaveThenNavigate } from "../hooks/useSaveThenNavigate";
import { useMultiSelect } from "../hooks/useMultiSelect";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { TagRenameDialog } from "../components/TagRenameDialog";
import { SkillDetailPanel } from "../components/SkillDetailPanel";
import { SkillRail } from "../components/SkillRail";
import { DetailSheet } from "../components/DetailSheet";
import { DetailEmptyState, DetailLoadingState } from "../components/DetailEmptyState";
import { saveDrafts } from "../components/markdown/useDocumentDraft";
import { LIBRARY_PATH, skillPath, type SkillRouteState } from "../lib/skillRoutes";
import { usePreloadMarkdownEditor } from "../components/markdown/markdownEditorModules";
import { MultiSelectToolbar } from "../components/MultiSelectToolbar";
import { BatchTagDialog } from "../components/BatchTagDialog";
import { BatchSyncAgentDialog } from "../components/BatchSyncAgentDialog";
import { SyncDots } from "../components/SyncDots";
import { presetCoverage, presetCoverageChange } from "../lib/presetCoverage";
import { ToggleSwitch } from "../components/ToggleSwitch";
import { CardActionMenu, type CardAction } from "../components/CardActionMenu";
import { SkillTagEditor } from "../components/SkillTagEditor";
import * as api from "../lib/tauri";
import { getTagColor, pruneStaleTagFilters, UNTAGGED_FILTER } from "../lib/skillTags";
import type {
  ManagedSkill,
  GitBackupStatus,
  SkillToolToggle,
} from "../lib/tauri";
import { getErrorMessage } from "../lib/error";
import { normalizeSkillSearch, skillSearchMatches } from "../lib/skillSearch";
import { countHiddenSelected, hiddenSelectionTexts } from "../lib/selectionVisibility";
import { buildSkillRows, renderedSkillIds, type SkillListRow } from "../lib/skillRows";
import { channelsForSkills } from "../lib/skillChannels";
import { SourcePicker } from "../components/SourcePicker";
import { TagFilterMenu } from "../components/TagFilterMenu";
import { ActiveFilterChips } from "../components/ActiveFilterChips";
import { activeFilterList, countTags } from "../lib/activeFilters";
import {
  buildSourceGroups,
  getSkillSourceInfo,
  sourceCandidates,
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

function centralDirName(skill: ManagedSkill) {
  return skill.central_path.split(/[\\/]/).filter(Boolean).pop() || skill.name;
}

export function MySkills() {
  usePreloadMarkdownEditor();
  const { t } = useTranslation();
  const navigate = useNavigate();
  const location = useLocation();
  const { skillId: routeSkillId } = useParams<{ skillId?: string }>();
  const openedFromLibrary = (location.state as SkillRouteState | null)?.fromLibrary === true;
  const [railCollapsed, setRailCollapsed] = useState(readRailCollapsed);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const {
    viewedPreset,
    activePreset,
    tools,
    managedSkills: skills,
    refreshPresets,
    refreshManagedSkills,
    refreshTools,
    applyPresetToDefault,
    loading: appLoading,
    projects,
    refreshProjects,
  } = useApp();
  const [viewMode, setViewMode, groupBySource, setGroupBySource] = useSkillViewMode();
  const refreshAfterDocumentSave = useDebouncedRefresh(refreshManagedSkills);
  // Grouping is a view preference, so it persists; which groups are open is
  // session state, because a group the user expanded once is not a statement
  // about the next launch.
  // Explicit open/closed choice per source. A source the user never touched
  // keeps its default: a group of one starts open, since collapsing it by
  // default would hide the only skill it holds without saving a row.
  const [groupOpen, setGroupOpen] = useState<Record<string, boolean>>({});
  const [sourceSelection, setSourceSelection] = useState<Set<string>>(new Set());
  const [filterMode, setFilterMode] = useState<"all" | "enabled" | "available">("all");
  // Which channel (`source_type`) a skill came through — git, skills.sh, a
  // site, a local install, an import. Distinct from the Source grouping below.
  const [channelFilters, setChannelFilters] = useState<Set<string>>(new Set());
  const [tagFilters, setTagFilters] = useState<Set<string>>(new Set());
  const [allTags, setAllTags] = useState<string[]>([]);
  // Tag management from the filter bar (#233): right-click a tag pill to
  // rename (dialog) or delete (confirm). Left-click stays "filter only".
  const [tagMenu, setTagMenu] = useState<{ tag: string; x: number; y: number } | null>(null);
  const [tagToRename, setTagToRename] = useState<string | null>(null);
  const [tagToDelete, setTagToDelete] = useState<string | null>(null);
  const [search, setSearch] = useState("");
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
  const [toolToggles, setToolToggles] = useState<SkillToolToggle[] | null>(null);
  const [togglingToolKey, setTogglingToolKey] = useState<string | null>(null);
  // Card icon clicks save in order, so a quick second click is never dropped.
  const agentToggleQueue = useRef<Promise<void>>(Promise.resolve());
  // Viewed preset's agent choices per member skill, for the card icons.
  const [presetSkillTools, setPresetSkillTools] = useState<{
    presetId: string;
    tools: Record<string, string[]>;
  } | null>(null);
  const [applyingPreset, setApplyingPreset] = useState(false);
  // Whether Apply would change anything for the viewed preset; null while unknown.
  const [presetNeedsApply, setPresetNeedsApply] = useState<{ presetId: string; value: boolean } | null>(null);
  const needsApplyRequest = useRef(0);
  const [allToggling, setAllToggling] = useState(false);
  const [allConfirm, setAllConfirm] = useState<{ enabled: boolean; skillIds: string[] } | null>(null);
  const [gitStatus, setGitStatus] = useState<GitBackupStatus | null>(null);
  const [gitRemoteConfig, setGitRemoteConfig] = useState("");
  const [tagEditSkillId, setTagEditSkillId] = useState<string | null>(null);
  const [menuSkillId, setMenuSkillId] = useState<string | null>(null);
  const [skillToDelete, setSkillToDelete] = useState<ManagedSkill | null>(null);
  const [tagInput, setTagInput] = useState("");

  const [presetSkillOrder, setPresetSkillOrder] = useState<string[]>([]);

  const viewedPresetName = viewedPreset?.name || t("mySkills.currentPresetFallback");

  // Fetch sort order whenever active preset changes
  useEffect(() => {
    if (!viewedPreset) {
      setPresetSkillOrder([]);
      return;
    }
    api.getPresetSkillOrder(viewedPreset.id).then(setPresetSkillOrder).catch(() => {});
  }, [viewedPreset, skills]);

  const viewedPresetId = viewedPreset?.id ?? null;
  const viewedPresetIdRef = useRef(viewedPresetId);
  viewedPresetIdRef.current = viewedPresetId;
  const refreshPresetSkillTools = useCallback(async () => {
    if (!viewedPresetId) {
      setPresetSkillTools(null);
      return;
    }
    try {
      const tools = await api.getPresetSkillTools(viewedPresetId);
      if (viewedPresetIdRef.current === viewedPresetId) {
        setPresetSkillTools({ presetId: viewedPresetId, tools });
      }
    } catch {
      if (viewedPresetIdRef.current === viewedPresetId) setPresetSkillTools(null);
    }
  }, [viewedPresetId]);

  useEffect(() => {
    void refreshPresetSkillTools();
  }, [refreshPresetSkillTools, skills, tools]);

  const refreshPresetNeedsApply = useCallback(async () => {
    const request = ++needsApplyRequest.current;
    if (!viewedPresetId) {
      setPresetNeedsApply(null);
      return;
    }
    try {
      const value = await api.getPresetNeedsApply(viewedPresetId);
      if (request === needsApplyRequest.current) {
        setPresetNeedsApply({ presetId: viewedPresetId, value });
      }
    } catch {
      if (request === needsApplyRequest.current) setPresetNeedsApply(null);
    }
  }, [viewedPresetId]);

  useEffect(() => {
    void refreshPresetNeedsApply();
  }, [refreshPresetNeedsApply, skills, tools, activePreset?.id]);

  const presetToolSets = useMemo(() => {
    const sets = new Map<string, Set<string>>();
    if (!presetSkillTools || presetSkillTools.presetId !== viewedPresetId) return sets;
    for (const [skillId, toolKeys] of Object.entries(presetSkillTools.tools)) {
      sets.set(skillId, new Set(toolKeys));
    }
    return sets;
  }, [presetSkillTools, viewedPresetId]);
  const viewedPresetIsActive = Boolean(viewedPreset && viewedPreset.id === activePreset?.id);
  const presetChoiceFor = (skill: ManagedSkill) => ({
    enabledTools: viewedPreset && skill.preset_ids.includes(viewedPreset.id)
      ? presetToolSets.get(skill.id) ?? null
      : null,
    showPendingSync: viewedPresetIsActive,
  });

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

  // Prune tag filters whose pill disappeared (e.g. its last skill was deleted),
  // otherwise a stale filter silently hides everything. An empty skill list
  // says nothing about which tags are valid, so wait for one before pruning.
  // A tag still carried by a loaded skill counts as available even when it is
  // missing from `allTags`: that list is refetched asynchronously and lags
  // `skills`, and in that window a rename would otherwise drop the filter that
  // `replaceTagInFilters` just moved onto the new name.
  useEffect(() => {
    if (skills.length === 0) return;
    const hasUntagged = skills.some((skill) => skill.tags.length === 0);
    const available = [...allTags, ...skills.flatMap((skill) => skill.tags)];
    setTagFilters((prev) => pruneStaleTagFilters(prev, available, hasUntagged));
  }, [allTags, skills]);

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

  // The Channel pills: the known channels always, plus any this build does not
  // name, so a skill is never unreachable by the filter that claims to list it.
  const channels = useMemo(() => channelsForSkills(skills), [skills]);

  // Whether the untagged pill has anything to filter: an empty pill would lie.
  const hasUntaggedSkill = useMemo(() => skills.some((s) => s.tags.length === 0), [skills]);
  const tagCounts = useMemo(() => countTags(skills), [skills]);

  // Names for the active-filter chips, from the whole library: a picked
  // location can drop out of the Source menu once a Type filter excludes it.
  const sourceLabels = useMemo(
    () => new Map(sourceCandidates(skills).map((candidate) => [candidate.key, candidate.label])),
    [skills]
  );
  const activeFilters = activeFilterList({
    t,
    channels: channelFilters,
    onRemoveChannel: (channel) => setChannelFilters(toggleFilter(channelFilters, channel)),
    sources: sourceSelection,
    sourceLabels,
    onRemoveSource: (key) => setSourceSelection(toggleFilter(sourceSelection, key)),
    tags: tagFilters,
    onRemoveTag: (tag) => setTagFilters(toggleFilter(tagFilters, tag)),
  });
  // The chips' "Clear all" clears what the chips show; search and the
  // Enabled/Available switch have their own visible state.
  const clearMenuFilters = () => {
    setChannelFilters(new Set());
    setSourceSelection(new Set());
    setTagFilters(new Set());
  };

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
    channelFilters.size > 0 ||
    tagFilters.size > 0 ||
    sourceSelection.size > 0 ||
    filterMode !== "all";
  const clearFilters = () => {
    setSearch("");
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

  const { filtered, sourceOptions, preSelectionSourceGroups } = useMemo(() => {
    const result = skills.filter((skill) => {
      const displayName = skillDisplayNames.get(skill.id) || skill.name;
      const matchesSearch = skillSearchMatches(normalizedQuery, [
        skill.name,
        displayName,
        centralDirName(skill),
        skill.description,
      ]);
      if (!matchesSearch) return false;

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

    // Always sort enabled skills first; within enabled group, use custom sort order
    if (viewedPreset) {
      result.sort((a, b) => {
        const aEnabled = a.preset_ids.includes(viewedPreset.id) ? 0 : 1;
        const bEnabled = b.preset_ids.includes(viewedPreset.id) ? 0 : 1;
        if (aEnabled !== bEnabled) return aEnabled - bEnabled;
        // Within same group, use preset sort order
        const aOrder = presetSkillOrder.indexOf(a.id);
        const bOrder = presetSkillOrder.indexOf(b.id);
        if (aOrder !== -1 && bOrder !== -1) return aOrder - bOrder;
        if (aOrder !== -1) return -1;
        if (bOrder !== -1) return 1;
        return a.name.localeCompare(b.name);
      });
    }

    // Candidates, and the grouping to reuse below, come from the result
    // *before* the source selection is applied. Otherwise picking a source
    // would remove the others from the menu the user needs in order to switch
    // sources.
    const groups = buildSourceGroups(result);
    const candidates = sourceCandidates(result);

    if (sourceSelection.size === 0) {
      return { filtered: result, sourceOptions: candidates, preSelectionSourceGroups: groups };
    }

    return {
      filtered: result.filter((skill) => sourceSelection.has(getSkillSourceInfo(skill).key)),
      sourceOptions: candidates,
      preSelectionSourceGroups: groups,
    };
  }, [skills, skillDisplayNames, normalizedQuery, channelFilters, tagFilters, sourceSelection, filterMode, viewedPreset, presetSkillOrder]);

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
      [...channelFilters].sort(),
      [...tagFilters].sort(),
      [...sourceSelection].sort(),
      filterMode,
      viewedPreset?.id ?? null,
    ]),
    escapeEnabled: !batchTagDialogOpen && !batchSyncDialogOpen && !batchDeleteConfirm,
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
    () => (routeSkillId ? skills.find((skill) => skill.id === routeSkillId) ?? null : null),
    [routeSkillId, skills]
  );

  // The open skill comes from the URL. Leaving it, by Escape, the back link,
  // the rail or J/K, saves its edits first and stays put if a save fails.
  // Back/forward and links elsewhere in the app cannot wait for a save; for
  // those the editor saves on close and keeps the draft if that fails.
  const routeSkillIdRef = useRef(routeSkillId);
  routeSkillIdRef.current = routeSkillId;

  const openSkill = useCallback((skillId: string) => {
    navigate(skillPath(skillId), { state: { fromLibrary: true } satisfies SkillRouteState });
  }, [navigate]);

  /** Back to the grid without saving: the skill is gone, or its edits are saved. */
  const exitToLibrary = useCallback(() => {
    if (openedFromLibrary) navigate(-1);
    else navigate(LIBRARY_PATH, { replace: true });
  }, [navigate, openedFromLibrary]);

  const saveOpenSkill = useCallback(async (): Promise<boolean> => {
    const skillId = routeSkillIdRef.current;
    if (!skillId) return true;
    const prefix = `library:${skillId}:`;
    const failed = await saveDrafts(prefix);
    if (failed.length === 0) return true;
    toast.error(
      t("mySkills.detail.saveBeforeLeaveFailed", {
        files: failed.map((key) => key.slice(prefix.length)).join(", "),
      })
    );
    return false;
  }, [t]);

  /** Runs `then` once the open skill's edits are saved, unless the user moved on meanwhile. */
  const afterSaving = useSaveThenNavigate(saveOpenSkill);

  const closeSkillPage = useCallback(() => {
    void afterSaving(exitToLibrary);
  }, [afterSaving, exitToLibrary]);

  const goToSkill = useCallback((skillId: string) => {
    if (skillId === routeSkillIdRef.current) return;
    void afterSaving(() => navigate(skillPath(skillId), { replace: true, state: location.state }));
  }, [afterSaving, navigate, location.state]);

  // The rail and J/K follow the grid's order, Source groups included.
  const railSkills = useMemo(
    () => (sourceGroups ? sourceGroups.flatMap((group) => group.skills) : filtered),
    [sourceGroups, filtered]
  );

  const stepSkill = useCallback((delta: -1 | 1) => {
    if (railSkills.length === 0) return;
    const index = railSkills.findIndex((skill) => skill.id === routeSkillIdRef.current);
    const next = index === -1
      ? railSkills[delta > 0 ? 0 : railSkills.length - 1]
      : railSkills[index + delta];
    if (next) goToSkill(next.id);
  }, [railSkills, goToSkill]);

  // A skill that was open and then left the library (deleted here, or by a
  // sync) closes its page. One never seen may still be on its way in, as
  // right after an install, so it gets a not-found page instead.
  const seenSkillIdRef = useRef<string | null>(null);
  useEffect(() => {
    if (selectedSkill) {
      seenSkillIdRef.current = selectedSkill.id;
    } else if (routeSkillId && seenSkillIdRef.current === routeSkillId) {
      seenSkillIdRef.current = null;
      exitToLibrary();
    }
  }, [selectedSkill, routeSkillId, exitToLibrary]);

  // Back on the grid, focus the card of the skill that was open last.
  const lastViewedIdRef = useRef<string | null>(null);
  useEffect(() => {
    if (routeSkillId) {
      lastViewedIdRef.current = routeSkillId;
      return;
    }
    const skillId = lastViewedIdRef.current;
    lastViewedIdRef.current = null;
    if (!skillId) return;
    const card = document.querySelector<HTMLElement>(`[data-skill-card="${window.CSS.escape(skillId)}"]`);
    if (!card) {
      // A search from the rail can hide the card; the search box is where to pick up.
      searchInputRef.current?.focus();
      return;
    }
    card.focus({ preventScroll: true });
    card.scrollIntoView({ block: "nearest" });
  }, [routeSkillId]);

  const toggleRail = () => {
    setRailCollapsed((prev) => {
      writeRailCollapsed(!prev);
      return !prev;
    });
  };

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  const handleDragEnd = useCallback(
    async (event: DragEndEvent) => {
      const { active, over } = event;
      if (!over || active.id === over.id || !viewedPreset) return;

      // Only reorder enabled skills (they are always at the front)
      const enabledSkills = filtered.filter((s) => s.preset_ids.includes(viewedPreset.id));
      const oldIndex = enabledSkills.findIndex((s) => s.id === active.id);
      const newIndex = enabledSkills.findIndex((s) => s.id === over.id);
      if (oldIndex === -1 || newIndex === -1) return;

      const reordered = [...enabledSkills];
      const [moved] = reordered.splice(oldIndex, 1);
      reordered.splice(newIndex, 0, moved);

      // Optimistic update
      setPresetSkillOrder(reordered.map((s) => s.id));

      try {
        await api.reorderPresetSkills(viewedPreset.id, reordered.map((s) => s.id));
      } catch {
        // Revert on failure
        await api.getPresetSkillOrder(viewedPreset.id).then(setPresetSkillOrder).catch(() => {});
      }
    },
    [filtered, viewedPreset]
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

  useEffect(() => {
    let cancelled = false;
    const loadToggles = async () => {
      if (!selectedSkill || !viewedPreset) {
        setToolToggles(null);
        return;
      }
      if (!selectedSkill.preset_ids.includes(viewedPreset.id)) {
        setToolToggles(null);
        return;
      }
      try {
        const toggles = await api.getSkillToolToggles(selectedSkill.id, viewedPreset.id);
        if (!cancelled) setToolToggles(toggles);
      } catch {
        if (!cancelled) setToolToggles(null);
      }
    };
    loadToggles();
    return () => {
      cancelled = true;
    };
  }, [selectedSkill, viewedPreset]);

  const handleToggleSkillTool = async (toolKey: string, enabled: boolean) => {
    if (!selectedSkill || !viewedPreset) return;
    setTogglingToolKey(toolKey);
    try {
      await api.setSkillToolToggle(selectedSkill.id, viewedPreset.id, toolKey, enabled);
      const [toggles] = await Promise.all([
        api.getSkillToolToggles(selectedSkill.id, viewedPreset.id),
        refreshPresetSkillTools(),
        refreshPresetNeedsApply(),
      ]);
      setToolToggles(toggles);
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    } finally {
      setTogglingToolKey(null);
    }
  };

  /** A card icon: saves the viewed preset's choice for that agent. Files move on apply. */
  const handleToggleSkillAgent = useCallback(
    (skill: ManagedSkill, toolKey: string, enabled: boolean) => {
      if (!viewedPreset) return;
      const presetId = viewedPreset.id;
      // The icon flips at once; a failed save reloads the saved choices.
      setPresetSkillTools((prev) => {
        if (!prev || prev.presetId !== presetId) return prev;
        const current = prev.tools[skill.id] ?? [];
        const next = enabled
          ? [...current.filter((key) => key !== toolKey), toolKey]
          : current.filter((key) => key !== toolKey);
        return { presetId, tools: { ...prev.tools, [skill.id]: next } };
      });
      agentToggleQueue.current = agentToggleQueue.current.then(async () => {
        try {
          await api.setSkillToolToggle(skill.id, presetId, toolKey, enabled);
        } catch (error: unknown) {
          toast.error(getErrorMessage(error, t("common.error")));
          await refreshPresetSkillTools();
        }
        await refreshPresetNeedsApply();
      });
    },
    [viewedPreset, t, refreshPresetSkillTools, refreshPresetNeedsApply]
  );

  const handleApplyPreset = async () => {
    if (!viewedPreset || applyingPreset) return;
    setApplyingPreset(true);
    try {
      // Icon clicks still saving must land before the preset is applied.
      await agentToggleQueue.current;
      await applyPresetToDefault(viewedPreset.id);
      toast.success(t("mySkills.applyPresetDone", { preset: viewedPreset.name }));
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
      // A refused target still leaves the rest applied.
      await Promise.all([refreshPresets(), refreshManagedSkills()]);
    } finally {
      await refreshPresetNeedsApply();
      setApplyingPreset(false);
    }
  };

  const presetApplied = Boolean(
    viewedPreset
      && presetNeedsApply?.presetId === viewedPreset.id
      && presetNeedsApply.value === false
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
          await api.deleteManagedSkill(skill.id);
          toast.success(`${skill.name} ${t("mySkills.deleted")}`);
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
    [t, scheduleRefreshAfterDelete]
  );

  const handleBatchDelete = async () => {
    const ids = Array.from(selectedIds);
    try {
      const result = await api.deleteManagedSkills(ids);

      if (result.deleted > 0) {
        toast.success(t("mySkills.batchDeleted", { count: result.deleted }));
      }
      if (result.failed.length > 0) {
        toast.error(t("mySkills.batchDeleteFailed", { count: result.failed.length }));
      }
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
    const count = togglableSelectedSkills.length;
    setBatchToggling(true);
    try {
      await api.setPresetSkills(
        viewedPreset.id,
        togglableSelectedSkills.map((skill) => skill.id),
        enabling
      );
      toast.success(enabling
        ? t("mySkills.batchEnabled", { count })
        : t("mySkills.batchDisabled", { count }));
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("mySkills.batchToggleFailed", { count })));
    } finally {
      await Promise.all([refreshManagedSkills(), refreshPresets()]);
      setBatchToggling(false);
    }
  };

  const filterCoverage = viewedPreset ? presetCoverage(filtered, viewedPreset.id) : "none";

  const runAllInFilter = async (change: { enabled: boolean; skillIds: string[] }) => {
    if (!viewedPreset || change.skillIds.length === 0) return;
    const count = change.skillIds.length;
    setAllToggling(true);
    try {
      await api.setPresetSkills(viewedPreset.id, change.skillIds, change.enabled);
      toast.success(change.enabled
        ? t("mySkills.batchEnabled", { count })
        : t("mySkills.batchDisabled", { count }));
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("mySkills.batchToggleFailed", { count })));
    } finally {
      await Promise.all([refreshManagedSkills(), refreshPresets()]);
      setAllToggling(false);
    }
  };

  const handleAllInFilter = () => {
    if (!viewedPreset || allToggling) return;
    const change = presetCoverageChange(filtered, viewedPreset.id);
    if (change.skillIds.length > 10) {
      setAllConfirm(change);
      return;
    }
    void runAllInFilter(change);
  };

  const handleBatchSyncAgents = async (agentKeys: string[]) => {
    const selectedSkillsList = skills.filter((s) => selectedIds.has(s.id));
    let synced = 0;
    let failed = 0;
    for (const skill of selectedSkillsList) {
      for (const agentKey of agentKeys) {
        if (skill.targets.some((target) => target.tool === agentKey)) continue;
        try {
          await api.syncSkillToTool(skill.id, agentKey);
          synced++;
        } catch {
          failed++;
        }
      }
    }
    if (synced > 0) {
      toast.success(t("mySkills.batchSynced", { count: synced }));
    }
    if (failed > 0) {
      toast.error(t("mySkills.batchSyncFailed", { count: failed }));
    }
    await Promise.all([refreshManagedSkills(), refreshTools()]);
  };

  const handleBatchRefresh = async () => {
    const refreshableSkills = skills.filter((skill) => selectedIds.has(skill.id) && canRefresh(skill));
    if (refreshableSkills.length === 0) return;

    setBatchUpdating(true);
    try {
      const result = await api.batchUpdateSkills(refreshableSkills.map((skill) => skill.id));
      if (result.refreshed > 0) {
        toast.success(t("mySkills.batchUpdated", { count: result.refreshed }));
      }
      if (result.source_gone.length > 0) {
        toast.info(t("mySkills.batchSourceGone", { count: result.source_gone.length }));
      }
      if (result.unchanged > 0) {
        toast.info(t("mySkills.batchAlreadyUpToDate", { count: result.unchanged }));
      }
      if (result.held_back.length > 0) {
        toast.warning(
          t("mySkills.batchHeldBack", {
            count: result.held_back.length,
            names: result.held_back.slice(0, 3).join("、"),
          })
        );
      }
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

  /** The update the user has been asked to confirm, and what it would remove. */
  const [pendingRemoval, setPendingRemoval] = useState<{
    skill: ManagedSkill;
    removals: api.PendingRemoval[];
    approval: string | null;
    /** Set when the pending replacement is a relink, so confirming re-uses the
     *  directory the user already chose instead of asking for it again. */
    relinkSource?: string;
  } | null>(null);

  const handleUpdateAvailableSkills = async () => {
    const updatableSkills = skills.filter(
      (skill) => skill.update_status === "update_available" && canRefresh(skill)
    );
    if (updatableSkills.length === 0) return;

    setBatchUpdating(true);
    try {
      const result = await api.batchUpdateSkills(updatableSkills.map((skill) => skill.id));
      if (result.refreshed > 0) {
        toast.success(t("mySkills.batchUpdated", { count: result.refreshed }));
      }
      if (result.source_gone.length > 0) {
        toast.info(t("mySkills.batchSourceGone", { count: result.source_gone.length }));
      }
      if (result.unchanged > 0) {
        toast.info(t("mySkills.batchAlreadyUpToDate", { count: result.unchanged }));
      }
      if (result.held_back.length > 0) {
        toast.warning(
          t("mySkills.batchHeldBack", {
            count: result.held_back.length,
            names: result.held_back.slice(0, 3).join("、"),
          })
        );
      }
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

  const handleTogglePreset = async (skill: ManagedSkill) => {
    if (!viewedPreset) return;
    const enabledInPreset = skill.preset_ids.includes(viewedPreset.id);
    try {
      if (enabledInPreset) {
        await api.removeSkillFromPreset(skill.id, viewedPreset.id);
      } else {
        await api.addSkillToPreset(skill.id, viewedPreset.id);
      }
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    } finally {
      await Promise.all([refreshManagedSkills(), refreshPresets()]);
    }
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
      }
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

  const canRefresh = (skill: ManagedSkill) =>
    skill.source_type === "git" ||
    skill.source_type === "skillssh" ||
    ((skill.source_type === "local" || skill.source_type === "import") && !!skill.source_ref);

  const anyRefreshableSelected = useMemo(
    () => skills.some((skill) => selectedIds.has(skill.id) && canRefresh(skill)),
    [skills, selectedIds]
  );
  const availableUpdateCount = useMemo(
    () => skills.filter((skill) => skill.update_status === "update_available" && canRefresh(skill)).length,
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

  const statusBadge = (skill: ManagedSkill) => {
    if (skill.update_status === "update_available") {
      return {
        label: "Update",
        className: "bg-amber-500/15 text-amber-600 dark:text-amber-400",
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

  return (
    <div className="app-page">
      {/* The grid stays mounted under an open skill, keeping its filters and
          scroll position, but out of reach of Tab and the screen reader. */}
      <div inert={!!routeSkillId} className="contents">
      <div className="app-page-header flex flex-wrap items-center justify-between gap-3 pb-4">
        <h1 className="app-page-title flex items-center gap-2">
          {t("mySkills.title")}
          <span className="app-badge">
            {skills.length}
          </span>
        </h1>

        {/* Page-wide commands live with the title; the toolbar below only
            shapes the list. */}
        <div className="flex flex-wrap items-center gap-2">
          {(() => {
            const meta = getGitStatusMeta(getGitToolbarMode());
            const Icon = meta.icon;
            return (
              <button
                type="button"
                onClick={() => navigate("/backup")}
                className={cn(
                  "inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-[13px] font-medium transition-colors hover:bg-surface-hover",
                  meta.className
                )}
                title={t("sidebar.backup")}
              >
                <Icon className={cn("h-3.5 w-3.5", meta.iconClassName)} />
                {meta.label}
              </button>
            );
          })()}
          <span aria-hidden="true" className="h-5 w-px bg-border-subtle" />
          <button
            type="button"
            onClick={handleCheckAllUpdates}
            disabled={checkingAll}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-border bg-surface px-2.5 text-[13px] font-medium text-secondary transition-colors hover:bg-surface-hover hover:text-primary disabled:opacity-50"
          >
            <RefreshCw className={cn("h-3.5 w-3.5", checkingAll && "animate-spin")} />
            {t("mySkills.updateActions.checkAll")}
          </button>
          {/* Stays up while the batch runs, or it would vanish mid-spin as
              the count reaches zero. */}
          {(availableUpdateCount > 0 || batchUpdating) && (
            <button
              type="button"
              onClick={handleUpdateAvailableSkills}
              disabled={batchUpdating}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-accent bg-accent px-3 text-[13px] font-medium text-on-accent transition-colors hover:border-accent-hover hover:bg-accent-hover disabled:opacity-50"
            >
              <RotateCcw className={cn("h-3.5 w-3.5", batchUpdating && "animate-spin")} />
              {t("mySkills.updateActions.updateAvailable", { count: availableUpdateCount })}
            </button>
          )}
          {viewedPreset && (
            <button
              type="button"
              onClick={() => { void handleApplyPreset(); }}
              disabled={applyingPreset || presetApplied}
              title={presetApplied
                ? t("mySkills.applyPresetUpToDate", { preset: viewedPreset.name })
                : t("mySkills.applyPresetHint", { preset: viewedPreset.name })}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-border bg-surface px-2.5 text-[13px] font-medium text-secondary transition-colors hover:bg-surface-hover hover:text-primary disabled:cursor-default disabled:opacity-50 disabled:hover:bg-surface disabled:hover:text-secondary"
            >
              {applyingPreset
                ? <Loader2 className="h-3.5 w-3.5 animate-spin" />
                : presetApplied
                  ? <CheckCircle2 className="h-3.5 w-3.5" />
                  : <Play className="h-3.5 w-3.5" />}
              {presetApplied ? t("mySkills.applied") : t("mySkills.applyToDefault")}
            </button>
          )}
        </div>
      </div>

      <div className="flex flex-col gap-3">
        <div className="app-toolbar">
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
            <div className="relative min-w-[200px] max-w-[320px] flex-1">
              <Search className="absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted" />
              <input
                type="text"
                ref={searchInputRef}
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={t("mySkills.searchPlaceholder")}
                className="app-input w-full pl-9"
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
              />
            </div>

            <div className="app-segmented app-toolbar-segmented shrink-0">
              {(["all", "enabled", "available"] as const).map((mode) => (
                <button
                  key={mode}
                  type="button"
                  aria-pressed={filterMode === mode}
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

            <div className="inline-flex shrink-0 items-center gap-2">
              <ToggleSwitch
                checked={filterCoverage === "all"}
                disabled={!viewedPreset || filtered.length === 0}
                loading={allToggling}
                onChange={handleAllInFilter}
                title={t("mySkills.allInFilterHint", { preset: viewedPresetName })}
              />
              <span className="text-[13px] text-secondary tabular-nums">
                {t("mySkills.allInFilter", { count: filtered.length })}
              </span>
            </div>

            <SourcePicker
              channels={channels}
              selectedChannels={channelFilters}
              onToggleChannel={(channel) => setChannelFilters(toggleFilter(channelFilters, channel))}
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
          </div>

          <div className="flex shrink-0 items-center gap-2">
            <div className="app-segmented app-toolbar-segmented shrink-0">
              {([
                ["grid", LayoutGrid, t("mySkills.viewGrid")],
                ["list", List, t("mySkills.viewList")],
              ] as const).map(([mode, Icon, label]) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() => setViewMode(mode)}
                  aria-pressed={viewMode === mode}
                  aria-label={label}
                  title={label}
                  className={cn(
                    "app-segmented-button px-2.5",
                    viewMode === mode && "app-segmented-button-active"
                  )}
                >
                  <Icon className="h-4 w-4" />
                </button>
              ))}
            </div>
            <button
              type="button"
              onClick={() => setGroupBySource(!groupBySource)}
              aria-pressed={groupBySource}
              className={cn(
                "app-toolbar-button app-toolbar-button-secondary w-10 justify-center px-0",
                groupBySource && "border-border-strong bg-surface-active text-primary hover:bg-surface-active"
              )}
              title={t("mySkills.groupBySource")}
              aria-label={t("mySkills.groupBySource")}
            >
              <FolderTree className="h-4 w-4" />
            </button>
            {/* Selection can stay active in either view. */}
            <button
              type="button"
              aria-pressed={isMultiSelect}
              onClick={() => isMultiSelect ? exitMultiSelect() : setIsMultiSelect(true)}
              className={cn(
                "app-toolbar-button app-toolbar-button-secondary",
                isMultiSelect && "border-border-strong bg-surface-active text-primary hover:bg-surface-active"
              )}
            >
              <SquareCheck className="h-4 w-4" />
              {isMultiSelect ? t("mySkills.cancelSelect") : t("mySkills.selectMode")}
            </button>
          </div>
        </div>

        <ActiveFilterChips filters={activeFilters} onClearAll={clearMenuFilters} />
      </div>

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
          <h3 className="mb-1.5 text-[14px] font-medium text-tertiary">{t("mySkills.noSkills")}</h3>
          <p className="text-[13px] text-muted">
            {skills.length === 0 ? t("mySkills.addFirst") : t("mySkills.noMatch")}
          </p>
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
              const label = row.group.label || t("mySkills.sourcePicker.unknownSource");
              const header = (
                <>
                  {row.expanded ? (
                    <ChevronDown className="h-3.5 w-3.5 shrink-0" />
                  ) : (
                    <ChevronRight className="h-3.5 w-3.5 shrink-0" />
                  )}
                  <span className="truncate">{label}</span>
                  <span className="shrink-0 text-[12px] font-medium text-faint">
                    {row.group.count}
                  </span>
                </>
              );
              const layout = cn(
                "flex items-center gap-1.5 rounded-md px-1 py-1.5 text-left text-[12px] font-medium text-muted",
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
            const badge = statusBadge(skill);
            const hasUpdate =
              skill.update_status === "update_available" && canRefresh(skill);
            // The header pill is hidden in multi-select, so the body badge has to
            // take over — otherwise the update state vanishes entirely.
            const showUpdatePill = hasUpdate && !isMultiSelect;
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
                    tagEditSkillId === skill.id || menuSkillId === skill.id
                      ? "relative z-30"
                      : undefined
                  }
                  handleTitle={t("mySkills.dragToReorder")}
                  handleClassName="absolute inset-0 flex cursor-grab items-center justify-center rounded-md text-faint opacity-0 transition-opacity hover:text-muted group-hover:opacity-100 focus:opacity-100 active:cursor-grabbing"
                >
                {(dragHandle) => (
                <div
                  data-skill-card={skill.id}
                  tabIndex={0}
                  className={cn(
                    "app-panel group relative flex h-full cursor-pointer flex-col shadow-card outline-none transition-[border-color,box-shadow] hover:border-border hover:shadow-card-hover focus-visible:border-accent-border",
                    isMultiSelect && selectedIds.has(skill.id) && "ring-1 ring-accent border-accent-border"
                  )}
                  onClick={() =>
                    isMultiSelect ? toggleSelect(skill.id) : openSkill(skill.id)
                  }
                  onKeyDown={(e) => {
                    if (e.target !== e.currentTarget || (e.key !== "Enter" && e.key !== " ")) return;
                    e.preventDefault();
                    if (isMultiSelect) toggleSelect(skill.id);
                    else openSkill(skill.id);
                  }}
                >
                  {deletingIds.has(skill.id) && (
                    <div className="absolute inset-0 z-20 flex items-center justify-center rounded-xl bg-white/70 dark:bg-black/70">
                      <Loader2 className="h-5 w-5 animate-spin text-muted" />
                    </div>
                  )}

                  <div className="flex items-center gap-2.5 px-3.5 pt-3 pb-1.5">
                    {/* Leading slot: the checkbox in multi-select, otherwise the drag
                        handle on hover. The enable toggle already shows state, so no dot. */}
                    {(isMultiSelect || canDrag) && (
                      <div className="relative flex h-4 w-4 shrink-0 items-center justify-center">
                        {isMultiSelect ? (
                          selectedIds.has(skill.id)
                            ? <SquareCheck className="h-3.5 w-3.5 text-accent" />
                            : <Square className="h-3.5 w-3.5 text-faint" />
                        ) : dragHandle}
                      </div>
                    )}
                    <h3
                      className="flex-1 truncate text-[14px] font-medium text-primary group-hover:text-secondary"
                      title={displayName}
                    >
                      {displayName}
                    </h3>
                    {showUpdatePill && (
                      <button
                        onClick={(e) => { e.stopPropagation(); handleRefreshSkill(skill); }}
                        disabled={updatingSkillId === skill.id}
                        className="inline-flex shrink-0 items-center gap-1 rounded-md bg-amber-500/15 px-2 py-0.5 text-[12px] font-medium text-amber-600 outline-none transition-colors hover:bg-amber-500/20 disabled:opacity-50 dark:text-amber-400"
                        title={refreshLabel(skill)}
                      >
                        <RotateCcw className={cn("h-2.5 w-2.5", updatingSkillId === skill.id && "animate-spin")} />
                        {t("mySkills.updateActions.update")}
                      </button>
                    )}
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
                          actions={skillMenuActions(skill)}
                        />
                        <ToggleSwitch
                          checked={enabledInPreset}
                          disabled={!viewedPreset}
                          onChange={() => handleTogglePreset(skill)}
                          title={enabledInPreset ? t("mySkills.enabledButton") : t("mySkills.enable")}
                        />
                      </>
                    )}
                  </div>

                  <div className="px-3.5 pb-3">
                    <p className="text-[13px] leading-[18px] text-muted truncate">
                      {skill.description || "—"}
                    </p>
                    {((badge && !showUpdatePill) || conflictIds.has(skill.id)) && (
                      <div className="mt-2 flex flex-wrap items-center gap-1.5">
                        {conflictIds.has(skill.id) && (
                          <button
                            onClick={(e) => { e.stopPropagation(); navigate("/backup"); }}
                            className="rounded-md bg-amber-500/15 px-2 py-0.5 text-[13px] font-medium text-amber-600 transition-colors hover:bg-amber-500/20 dark:text-amber-400"
                            title={t("mySkills.needsAttentionHint")}
                          >
                            {t("mySkills.needsAttention")}
                          </button>
                        )}
                        {badge && !showUpdatePill && (
                          <span
                            className={cn(
                              "rounded-md px-2 py-0.5 text-[13px] font-medium",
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
                              className="rounded-md border border-border-subtle px-2 py-0.5 text-[12px] font-medium text-secondary transition-colors hover:bg-surface-hover disabled:opacity-50"
                            >
                              {t("mySkills.updateActions.relink")}
                            </button>
                            <button
                              onClick={(e) => { e.stopPropagation(); handleDetachSource(skill); }}
                              disabled={updatingSkillId === skill.id}
                              className="rounded-md border border-border-subtle px-2 py-0.5 text-[12px] font-medium text-muted transition-colors hover:bg-surface-hover hover:text-secondary disabled:opacity-50"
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
                      {enabledInPreset && (
                        <>
                          <span className="text-faint">·</span>
                          <span className="truncate text-[12px] font-medium text-amber-600 dark:text-amber-400/80">
                            {viewedPresetName}
                          </span>
                        </>
                      )}
                    </div>
                    <SyncDots
                      className="shrink-0"
                      skill={skill}
                      tools={tools}
                      limit={6}
                      onToggle={
                        isMultiSelect || !viewedPreset
                          ? undefined
                          : (tool, enabled) => handleToggleSkillAgent(skill, tool, enabled)
                      }
                      presetChoice={viewedPreset ? presetChoiceFor(skill) : undefined}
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
                className={menuSkillId === skill.id ? "relative z-30" : undefined}
                handleTitle={t("mySkills.dragToReorder")}
                handleClassName="absolute inset-0 flex cursor-grab items-center justify-center rounded-md text-faint opacity-0 transition-opacity hover:text-muted group-hover:opacity-100 focus:opacity-100 active:cursor-grabbing"
              >
              {(dragHandle) => (
              <div
                data-skill-card={skill.id}
                tabIndex={0}
                className={cn(
                  "app-panel group relative flex cursor-pointer items-center gap-3.5 rounded-xl border-transparent px-3.5 py-3 outline-none transition-all hover:border-border hover:bg-surface-hover focus-visible:border-accent-border",
                  isMultiSelect && selectedIds.has(skill.id) && "ring-1 ring-accent border-accent-border"
                )}
                onClick={() =>
                  isMultiSelect ? toggleSelect(skill.id) : openSkill(skill.id)
                }
                onKeyDown={(e) => {
                  if (e.target !== e.currentTarget || (e.key !== "Enter" && e.key !== " ")) return;
                  e.preventDefault();
                  if (isMultiSelect) toggleSelect(skill.id);
                  else openSkill(skill.id);
                }}
              >
                {deletingIds.has(skill.id) && (
                  <div className="absolute inset-0 z-20 flex items-center justify-center rounded-xl bg-white/70 dark:bg-black/70">
                    <Loader2 className="h-5 w-5 animate-spin text-muted" />
                  </div>
                )}
                {/* Leading slot: the checkbox in multi-select, otherwise the drag
                    handle on hover. The enable toggle already shows state, so no dot. */}
                {(isMultiSelect || canDrag) && (
                  <div className="relative flex h-4 w-4 shrink-0 items-center justify-center">
                    {isMultiSelect ? (
                      selectedIds.has(skill.id)
                        ? <SquareCheck className="h-3.5 w-3.5 text-accent" />
                        : <Square className="h-3.5 w-3.5 text-faint" />
                    ) : dragHandle}
                  </div>
                )}

                <h3
                  className="w-[180px] shrink-0 truncate text-[14px] font-medium text-secondary group-hover:text-primary"
                  title={displayName}
                >
                  {displayName}
                </h3>

                <p className="min-w-0 flex-1 truncate text-[13px] text-muted">
                  {skill.description || "—"}
                </p>

                <div className="flex shrink-0 items-center gap-1.5">
                  {skill.tags.map((tag) => (
                    <span
                      key={tag}
                      className={cn(
                        "inline-flex items-center rounded-md px-1.5 py-0.5 text-[12px] font-medium",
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
                      className="rounded-md bg-amber-500/15 px-2 py-0.5 text-[12px] font-medium text-amber-600 transition-colors hover:bg-amber-500/20 dark:text-amber-400"
                      title={t("mySkills.needsAttentionHint")}
                    >
                      {t("mySkills.needsAttention")}
                    </button>
                  )}
                  {hasUpdate && !isMultiSelect ? (
                    <button
                      onClick={(e) => { e.stopPropagation(); handleRefreshSkill(skill); }}
                      disabled={updatingSkillId === skill.id}
                      className="inline-flex shrink-0 items-center gap-1 rounded-md bg-amber-500/15 px-2 py-0.5 text-[12px] font-medium text-amber-600 outline-none transition-colors hover:bg-amber-500/20 disabled:opacity-50 dark:text-amber-400"
                      title={refreshLabel(skill)}
                    >
                      <RotateCcw className={cn("h-2.5 w-2.5", updatingSkillId === skill.id && "animate-spin")} />
                      {t("mySkills.updateActions.update")}
                    </button>
                  ) : badge && (
                    <span
                      className={cn(
                        "rounded-md px-2 py-0.5 text-[12px] font-medium",
                        badge.className
                      )}
                    >
                      {badge.label}
                    </span>
                  )}
                  <SyncDots
                    skill={skill}
                    tools={tools}
                    limit={6}
                    size="sm"
                    onToggle={
                      isMultiSelect || !viewedPreset
                        ? undefined
                        : (tool, enabled) => handleToggleSkillAgent(skill, tool, enabled)
                    }
                    presetChoice={viewedPreset ? presetChoiceFor(skill) : undefined}
                  />
                  <span className="inline-flex items-center gap-1 text-[13px] text-muted">
                    {sourceIcon(skill.source_type)}
                    {sourceTypeLabel(skill)}
                  </span>
                  {enabledInPreset && (
                    <span className="text-[13px] font-medium text-amber-600 dark:text-amber-400/80">
                      {viewedPresetName}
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
                      actions={skillMenuActions(skill)}
                    />
                    <ToggleSwitch
                      checked={enabledInPreset}
                      disabled={!viewedPreset}
                      onChange={() => handleTogglePreset(skill)}
                      title={enabledInPreset ? t("mySkills.enabledButton") : t("mySkills.enable")}
                    />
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
      </div>

      {routeSkillId && !selectedSkill && (
        <DetailSheet
          open={true}
          title=""
          backLabel={t("sidebar.mySkills")}
          onClose={exitToLibrary}
        >
          {appLoading ? <DetailLoadingState /> : <DetailEmptyState text={t("mySkills.detail.notFound")} />}
        </DetailSheet>
      )}

      <SkillDetailPanel
        key={selectedSkill?.id ?? "skill-detail-empty"}
        skill={selectedSkill}
        onClose={closeSkillPage}
        backLabel={t("sidebar.mySkills")}
        saveOnClose
        onStep={stepSkill}
        rail={selectedSkill ? {
          collapsed: railCollapsed,
          label: t("mySkills.rail.label"),
          render: (files) => (
            <SkillRail
              items={railSkills.map((skill) => ({ id: skill.id, name: skillDisplayNames.get(skill.id) || skill.name }))}
              active={{ id: selectedSkill.id, name: skillDisplayNames.get(selectedSkill.id) || selectedSkill.name }}
              files={files}
              search={search}
              onSearchChange={setSearch}
              filterSummary={hasActiveFilters ? { shown: filtered.length, total: skills.length, onClear: clearFilters } : null}
              collapsed={railCollapsed}
              onToggleCollapse={toggleRail}
              onSelect={goToSkill}
              onStep={stepSkill}
            />
          ),
        } : undefined}
        tools={tools}
        toolToggles={toolToggles}
        togglingTool={togglingToolKey}
        onToggleTool={handleToggleSkillTool}
        isActivePreset={viewedPresetIsActive}
        projects={projects}
        onProjectsChanged={refreshProjects}
        viewedPresetName={viewedPreset ? viewedPresetName : null}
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
        onDocumentSaved={refreshAfterDocumentSave}
      />

      <ConfirmDialog
        open={pendingRemoval !== null}
        tone="warning"
        title={t("mySkills.updateActions.removalTitle")}
        message={t("mySkills.updateActions.removalMessage", {
          name: pendingRemoval?.skill.name ?? "",
          count: pendingRemoval?.removals.length ?? 0,
        })}
        // Every path, never a truncated sample: recognising one's own file is
        // the whole point, and it might be the twenty-first.
        details={pendingRemoval?.removals.map((r) =>
          r.location === "library" ? r.path : `${r.location}: ${r.path}`
        )}
        confirmLabel={t("mySkills.updateActions.removalConfirm")}
        onClose={() => setPendingRemoval(null)}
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
        open={allConfirm !== null}
        tone="warning"
        title={t("mySkills.allInFilterConfirmTitle")}
        message={allConfirm?.enabled
          ? t("mySkills.allInFilterConfirmAdd", { count: allConfirm.skillIds.length, preset: viewedPresetName })
          : t("mySkills.allInFilterConfirmRemove", { count: allConfirm?.skillIds.length ?? 0, preset: viewedPresetName })}
        onClose={() => setAllConfirm(null)}
        onConfirm={async () => {
          if (allConfirm) await runAllInFilter(allConfirm);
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
            className="fixed z-50 min-w-[140px] overflow-hidden rounded-lg border border-border bg-surface py-1 shadow-overlay"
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
    </div>
  );
}

const RAIL_COLLAPSED_KEY = "skills-manager.skillRail.collapsed";

function readRailCollapsed(): boolean {
  try {
    return localStorage.getItem(RAIL_COLLAPSED_KEY) === "true";
  } catch {
    return false;
  }
}

function writeRailCollapsed(collapsed: boolean) {
  try {
    localStorage.setItem(RAIL_COLLAPSED_KEY, String(collapsed));
  } catch {
    return;
  }
}
