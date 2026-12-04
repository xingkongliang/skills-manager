import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  ArrowLeft,
  ArrowUpRight,
  Binary,
  CloudOff,
  Copy,
  FileWarning,
  FileX,
  FolderOpen,
  Github,
  Globe,
  HardDrive,
  RefreshCw,
  RotateCcw,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { openUrl } from "@tauri-apps/plugin-opener";
import { writeText as clipboardWriteText } from "@tauri-apps/plugin-clipboard-manager";
import { cn, compactHomePath } from "../utils";
import { getErrorMessage } from "../lib/error";
import {
  getSkillDocument,
  listSkillFiles,
  readSkillFile,
  revealSkillFolder,
  writeSkillFile,
  type ManagedSkill,
  type Project,
  type SkillDocument,
  type SkillFile,
  type SkillFileContent,
  type SkillToolToggle,
  type ToolInfo,
} from "../lib/tauri";
import { DetailSheet } from "./DetailSheet";
import { MarkdownWorkbench } from "./markdown/MarkdownWorkbench";
import { DocumentPanel } from "./markdown/DocumentPanel";
import { DocumentUnavailablePaper } from "./markdown/DocumentUnavailablePaper";
import { documentLoadFailure, type DocumentLoadFailure } from "./markdown/documentLoadFailure";
import { AgentToggleSection, type AgentToggleItem } from "./AgentToggleSection";
import { SkillProjectsSection } from "./SkillProjectsSection";
import { SyncDots } from "./SyncDots";
import { CardActionMenu, type CardAction } from "./CardActionMenu";
import { SkillTagEditor } from "./SkillTagEditor";
import { resolveRelativePath } from "../lib/relativeLink";
import { DetailEmptyPaper, DetailEmptyState, DetailPaper } from "./DetailPaper";
import { ToggleSwitch } from "./ToggleSwitch";
import { useMarkdownPreferences } from "../hooks/useMarkdownPreferences";

type DocumentSelection =
  | { kind: "main" }
  | { kind: "file"; path: string };

interface Props {
  skill: ManagedSkill | null;
  onClose: () => void;
  tools?: ToolInfo[];
  toolToggles?: SkillToolToggle[] | null;
  togglingTool?: string | null;
  onToggleTool?: (tool: string, enabled: boolean) => void;
  /** Whether `toolToggles` belong to the active preset, the only one that deploys. */
  isActivePreset: boolean;
  projects?: Project[];
  onProjectsChanged?: () => void;
  /** Name of the preset being viewed; null when none is. */
  viewedPresetName?: string | null;
  /** Whether the skill is in the viewed preset. */
  inViewedPreset?: boolean;
  /** Same as the card's switch: adds the skill to, or removes it from, the viewed preset. */
  onTogglePreset?: () => void;
  /** The card's "…" menu, so the two never drift apart. */
  menuActions?: CardAction[];
  /** Whether the skill has a source to update or reimport from. */
  canRefresh?: boolean;
  refreshLabel?: string;
  updating?: boolean;
  checking?: boolean;
  onRefresh?: () => void;
  onCheckUpdate?: () => void;
  onRelinkSource?: () => void;
  onDetachSource?: () => void;
  allTags?: string[];
  /** Resolves true once the tag is added. */
  onAddTag?: (tag: string) => Promise<boolean>;
  onRemoveTag?: (tag: string) => void;
  onDocumentSaved?: () => void;
}

export function SkillDetailPanel(props: Props) {
  if (!props.skill) return null;
  return <SkillDetailPanelContent {...props} skill={props.skill} />;
}

function SkillDetailPanelContent({
  skill,
  onClose,
  tools,
  toolToggles,
  togglingTool,
  onToggleTool,
  isActivePreset,
  projects,
  onProjectsChanged,
  viewedPresetName,
  inViewedPreset = false,
  onTogglePreset,
  menuActions,
  canRefresh,
  refreshLabel,
  updating,
  checking,
  onRefresh,
  onCheckUpdate,
  onRelinkSource,
  onDetachSource,
  allTags,
  onAddTag,
  onRemoveTag,
  onDocumentSaved,
}: Props & { skill: ManagedSkill }) {
  const { t, i18n } = useTranslation();
  const [markdownPreferences, setMarkdownPreferences] = useMarkdownPreferences();
  const [selection, setSelection] = useState<DocumentSelection>({ kind: "main" });
  const [doc, setDoc] = useState<SkillDocument | null>(null);
  const [docFailure, setDocFailure] = useState<DocumentLoadFailure | null>(null);
  const [filesResult, setFilesResult] = useState<{ version: string; files: SkillFile[] | null } | null>(null);
  const [fileResult, setFileResult] = useState<{
    path: string;
    content: SkillFileContent | null;
  } | null>(null);
  const [loading, setLoading] = useState(true);
  const [tagEditing, setTagEditing] = useState(false);
  const [tagValue, setTagValue] = useState("");
  const localRequestIdRef = useRef(0);
  const filesRequestedRef = useRef<string | null>(null);
  const fileRequestIdRef = useRef(0);
  const fileRequestPathRef = useRef<string | null>(null);
  const skillId = skill.id;
  const openFilePath = selection.kind === "file" ? selection.path : null;
  const localDocVersion = `${skill.id}:${skill.updated_at}`;

  useEffect(() => {
    localRequestIdRef.current += 1;
    const requestId = localRequestIdRef.current;

    getSkillDocument(skillId)
      .then((nextDoc) => {
        if (requestId === localRequestIdRef.current) {
          setDoc(nextDoc);
          setDocFailure(null);
        }
      })
      .catch((error: unknown) => {
        if (requestId === localRequestIdRef.current) {
          setDoc(null);
          setDocFailure(documentLoadFailure(error));
        }
      })
      .finally(() => {
        if (requestId === localRequestIdRef.current) {
          setLoading(false);
        }
      });
  }, [skillId, localDocVersion]);

  const needsFiles = !markdownPreferences.panelCollapsed || selection.kind === "file";
  useEffect(() => {
    if (!needsFiles) return;
    if (filesRequestedRef.current === localDocVersion) return;
    filesRequestedRef.current = localDocVersion;

    listSkillFiles(skillId)
      .then((list) => {
        if (filesRequestedRef.current === localDocVersion) setFilesResult({ version: localDocVersion, files: list });
      })
      .catch(() => {
        if (filesRequestedRef.current === localDocVersion) setFilesResult({ version: localDocVersion, files: null });
      });
  }, [needsFiles, skillId, localDocVersion]);

  // A stale list keeps showing until the fresh one arrives, so the panel
  // does not collapse to a loading line and lose its scroll position.
  const files = filesResult?.files ?? null;
  const filesFailed = filesResult !== null && filesResult.files === null;
  const openFileListed = openFilePath !== null && !!files?.some((f) => f.relative_path === openFilePath);

  useEffect(() => {
    fileRequestIdRef.current += 1;
    const requestId = fileRequestIdRef.current;
    fileRequestPathRef.current = null;
    if (!openFilePath || !openFileListed) return;
    fileRequestPathRef.current = openFilePath;

    // `content: null` records a failed read.
    readSkillFile(skillId, openFilePath)
      .then((content) => {
        if (requestId === fileRequestIdRef.current) setFileResult({ path: openFilePath, content });
      })
      .catch(() => {
        if (requestId === fileRequestIdRef.current) setFileResult({ path: openFilePath, content: null });
      });
  }, [openFilePath, openFileListed, skillId, localDocVersion]);

  const activeDoc = doc?.skill_id === skill.id ? doc : null;
  const mainFilename = activeDoc?.filename ?? "SKILL.md";

  const selectFile = (path: string) => {
    if (path.toLowerCase() === mainFilename.toLowerCase()) {
      setSelection({ kind: "main" });
    } else {
      setSelection({ kind: "file", path });
    }
  };

  // Links resolve against the folder of the document they appear in. One
  // that climbs out of the skill keeps its written form, which no listed
  // file can match, so the file view reports it as not found.
  const openRelativeLink = (fromFile: string) => (path: string) => {
    selectFile(resolveRelativePath(fromFile, path) ?? path);
  };
  const toggleItems: AgentToggleItem[] = (toolToggles ?? []).map((toggle) => ({
    key: toggle.tool,
    displayName: toggle.display_name,
    enabled: toggle.enabled,
    deployed: toggle.deployed,
    isAvailable: toggle.installed && toggle.globally_enabled,
    disabled: !toggle.installed || !toggle.globally_enabled,
    badgeLabel: !toggle.installed
      ? t("mySkills.agentToggleNotInstalled")
      : !toggle.globally_enabled
        ? t("mySkills.agentToggleDisabledGlobally")
        : null,
  }));

  const statusBadge =
    skill.update_status === "source_gone"
      ? t("mySkills.updateStatus.sourceGone")
      : skill.update_status === "source_missing"
        ? t("mySkills.updateStatus.sourceMissing")
        : skill.update_status === "error"
          ? t("mySkills.updateStatus.error")
          : null;
  const showUpdatePill = skill.update_status === "update_available" && !!canRefresh && !!onRefresh;

  const actions = (
    <>
      {statusBadge && (
        <span className={cn(
          "rounded-full px-2 py-0.5 text-[11px] font-medium",
          skill.update_status === "source_gone" ? "bg-surface-active text-muted" : "bg-danger-bg text-danger",
        )}>
          {statusBadge}
        </span>
      )}
      {showUpdatePill && (
        <button
          type="button"
          onClick={onRefresh}
          disabled={updating}
          className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full bg-amber-500/12 px-2.5 text-[12px] font-medium text-amber-600 outline-none transition-colors hover:bg-amber-500/20 disabled:opacity-50 dark:text-amber-400"
          title={refreshLabel}
        >
          <RotateCcw className={cn("h-3 w-3", updating && "animate-spin")} />
          {t("mySkills.updateActions.update")}
        </button>
      )}
      {menuActions && menuActions.length > 0 && (
        <CardActionMenu label={t("mySkills.moreActions")} actions={menuActions} size="md" />
      )}
    </>
  );

  const handleAddTag = async (raw?: string) => {
    if (!onAddTag) return;
    const value = (raw ?? tagValue).trim();
    if (!value || skill.tags.includes(value)) {
      setTagValue("");
      return;
    }
    if (await onAddTag(value)) {
      setTagEditing(false);
      setTagValue("");
    }
  };

  const meta = onAddTag && onRemoveTag ? (
    <SkillTagEditor
      tags={skill.tags}
      allTags={allTags ?? skill.tags}
      editing={tagEditing}
      value={tagValue}
      onValueChange={setTagValue}
      onStartEditing={() => { setTagEditing(true); setTagValue(""); }}
      onStopEditing={() => { setTagEditing(false); setTagValue(""); }}
      onAdd={(tag) => { void handleAddTag(tag); }}
      onRemove={onRemoveTag}
      emptyAddLabel={t("mySkills.tags.addTagShort")}
    />
  ) : skill.tags.length > 0 ? (
    <div className="flex flex-wrap items-center gap-1">
      {skill.tags.map((tag) => (
        <span
          key={tag}
          className="inline-flex items-center rounded-full bg-surface-hover px-2 py-0.5 text-[11px] font-medium text-secondary"
        >
          {tag}
        </span>
      ))}
    </div>
  ) : null;

  const aside = (
    <div className="divide-y divide-border-faint">
      <section className="px-5 py-4">
        <div className="flex min-w-0 items-center justify-between gap-2">
          <h3 className="app-section-title min-w-0 truncate">
            {viewedPresetName ? (
              <>
                {t("mySkills.detail.preset")} · <span className="normal-case tracking-normal">{viewedPresetName}</span>
              </>
            ) : (
              t("mySkills.detail.agents")
            )}
          </h3>
          {viewedPresetName && onTogglePreset && (
            <ToggleSwitch
              checked={inViewedPreset}
              onChange={onTogglePreset}
              title={inViewedPreset ? t("mySkills.enabledButton") : t("mySkills.enable")}
            />
          )}
        </div>
        {/* Rows only while the skill is in the preset: right after it is
            switched off, the toggles still in hand belong to the old state. */}
        {toolToggles && onToggleTool && (inViewedPreset || !viewedPresetName) ? (
          <AgentToggleSection
            className="mt-2"
            items={toggleItems}
            togglingKey={togglingTool}
            onToggle={onToggleTool}
            showPendingSync={isActivePreset}
          />
        ) : tools ? (
          <div className="mt-2">
            <div className="text-[12px] text-muted">{t("mySkills.detail.deployedTo")}</div>
            <SyncDots className="mt-1.5 flex-wrap" skill={skill} tools={tools} includeOrphan />
          </div>
        ) : null}
      </section>

      {projects && projects.length > 0 && (
        <section className="px-5 py-4">
          <SkillProjectsSection skill={skill} projects={projects} onChanged={onProjectsChanged} />
        </section>
      )}

      <section className="px-5 py-4">
        <h3 className="app-section-title">{t("mySkills.detail.source")}</h3>
        <SourceDetails
          skill={skill}
          locale={i18n.language}
          checking={!!checking}
          updating={!!updating}
          onCheckUpdate={onCheckUpdate}
          onRelinkSource={onRelinkSource}
          onDetachSource={onDetachSource}
        />
      </section>
    </div>
  );

  const loadingPaper = <DetailEmptyPaper loading text={t("common.loading")} />;

  const syncSavedFileResult = (path: string, contents: string) => {
    const next = { path, content: { relative_path: path, content_kind: "text" as const, text: contents } };
    if (fileRequestPathRef.current === path) {
      fileRequestIdRef.current += 1;
      setFileResult(next);
    } else {
      setFileResult((prev) => (prev?.path === path && prev.content ? next : prev));
    }
  };

  let body: ReactNode;
  if (selection.kind === "file") {
    body = (
      <SkillFileDocument
        skillId={skill.id}
        mainFilename={mainFilename}
        files={files}
        filesFailed={filesFailed}
        openFilePath={selection.path}
        openFileListed={openFileListed}
        fileContent={fileResult?.path === selection.path ? fileResult.content : null}
        fileFailed={fileResult?.path === selection.path && fileResult.content === null}
        onBack={() => setSelection({ kind: "main" })}
        onRelativeLink={openRelativeLink}
        onSaved={(path, contents) => {
          syncSavedFileResult(path, contents);
          if (doc && doc.skill_id === skill.id && doc.filename === path) {
            localRequestIdRef.current += 1;
            setDoc({ ...doc, content: contents });
          }
          onDocumentSaved?.();
        }}
      />
    );
  } else if (loading) {
    body = loadingPaper;
  } else {
    body = activeDoc ? (
      <MarkdownWorkbench
        key={`library:${skill.id}:${activeDoc.filename}`}
        documentKey={`library:${skill.id}:${activeDoc.filename}`}
        content={activeDoc.content}
        filename={activeDoc.filename}
        save={(expected, contents) => writeSkillFile(skill.id, activeDoc.filename, expected, contents)}
        onSaved={(contents) => {
          localRequestIdRef.current += 1;
          setDoc((prev) => (prev && prev.skill_id === skill.id ? { ...prev, content: contents } : prev));
          syncSavedFileResult(activeDoc.filename, contents);
          onDocumentSaved?.();
        }}
        onRelativeLink={openRelativeLink(activeDoc.filename)}
      />
    ) : (
      <DocumentUnavailablePaper failure={docFailure} />
    );
  }

  const navigation = (
    <DocumentPanel
      collapsed={markdownPreferences.panelCollapsed}
      onToggleCollapse={() => setMarkdownPreferences({ panelCollapsed: !markdownPreferences.panelCollapsed })}
      files={{
        mainFilename,
        files,
        failed: filesFailed,
        selectedPath: selection.kind === "main" ? mainFilename : selection.path,
        onSelectFile: selectFile,
      }}
    />
  );

  const sourceType = sourceTypeLabel(skill.source_type);
  const sourceShort = shortSourceRef(skill.source_ref);

  return (
    <DetailSheet
      open={true}
      title={skill.name}
      icon={sourceIcon(skill.source_type, "h-[18px] w-[18px]")}
      subtitle={sourceShort ? `${sourceType} · ${sourceShort}` : sourceType}
      description={skill.description}
      meta={meta}
      actions={actions}
      navigation={navigation}
      aside={aside}
      onClose={onClose}
    >
      {body}
    </DetailSheet>
  );
}

function sourceIcon(type: string, className = "h-3.5 w-3.5") {
  const Icon = type === "git" || type === "skillssh"
    ? Github
    : type === "local" || type === "import"
      ? HardDrive
      : Globe;
  return <Icon className={cn("shrink-0", className)} />;
}

function sourceTypeLabel(type: string) {
  return type === "skillssh" ? "skills.sh" : type;
}

/** `owner/repo` for a web address, a `~`-shortened path otherwise. */
function shortSourceRef(ref: string | null): string | null {
  if (!ref) return null;
  if (/^https?:\/\//i.test(ref)) {
    try {
      const parts = new URL(ref).pathname.split("/").filter(Boolean);
      if (parts.length >= 2) return `${parts[0]}/${parts[1].replace(/\.git$/, "")}`;
      return new URL(ref).host;
    } catch {
      return ref;
    }
  }
  return compactHomePath(ref);
}

function formatRelativeTime(ms: number, locale: string): string {
  const seconds = Math.round((ms - Date.now()) / 1000);
  const abs = Math.abs(seconds);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (abs < 60) return rtf.format(seconds, "second");
  if (abs < 3600) return rtf.format(Math.round(seconds / 60), "minute");
  if (abs < 86400) return rtf.format(Math.round(seconds / 3600), "hour");
  if (abs < 86400 * 30) return rtf.format(Math.round(seconds / 86400), "day");
  if (abs < 86400 * 365) return rtf.format(Math.round(seconds / (86400 * 30)), "month");
  return rtf.format(Math.round(seconds / (86400 * 365)), "year");
}

function SourceDetails({
  skill,
  locale,
  checking,
  updating,
  onCheckUpdate,
  onRelinkSource,
  onDetachSource,
}: {
  skill: ManagedSkill;
  locale: string;
  checking: boolean;
  updating: boolean;
  onCheckUpdate?: () => void;
  onRelinkSource?: () => void;
  onDetachSource?: () => void;
}) {
  const { t } = useTranslation();
  const ref = skill.source_ref;
  const isUrl = !!ref && /^https?:\/\//i.test(ref);
  const revision = skill.source_revision;
  const newRevision =
    skill.update_status === "update_available"
    && skill.remote_revision
    && skill.remote_revision !== revision
      ? skill.remote_revision
      : null;
  const missingLocalSource =
    skill.update_status === "source_missing"
    && (skill.source_type === "local" || skill.source_type === "import");

  const openSource = (url: string) => {
    openUrl(url).catch((error: unknown) => {
      toast.error(getErrorMessage(error, t("common.error")));
    });
  };

  // Label left, value right-aligned and truncated with the full value in its
  // title. Only branch, subpath and revision are code, so only they are mono.
  // The source type is in the header's summary line, so it is not repeated here.
  const rows: { label: string; value: ReactNode; title?: string; mono?: boolean }[] = [];
  if (ref) {
    rows.push({
      label: t("mySkills.detail.location"),
      title: ref,
      value: isUrl ? (
        <button
          type="button"
          onClick={() => openSource(ref)}
          className="inline-flex max-w-full items-center gap-0.5 text-accent-light hover:underline"
        >
          <span className="truncate">{shortSourceRef(ref)}</span>
          <ArrowUpRight className="h-3 w-3 shrink-0" />
        </button>
      ) : (
        compactHomePath(ref)
      ),
    });
  }
  if (skill.source_branch) {
    rows.push({ label: t("mySkills.sourceBranch"), value: skill.source_branch, title: skill.source_branch, mono: true });
  }
  if (skill.source_subpath) {
    rows.push({ label: t("mySkills.sourceSubpath"), value: skill.source_subpath, title: skill.source_subpath, mono: true });
  }
  if (revision) {
    rows.push({
      label: t("mySkills.sourceRevision"),
      title: newRevision ? `${revision} → ${newRevision}` : revision,
      mono: true,
      value: newRevision ? (
        <>
          {revision.slice(0, 7)} →{" "}
          <span className="text-amber-600 dark:text-amber-400">{newRevision.slice(0, 7)}</span>
        </>
      ) : (
        revision.slice(0, 7)
      ),
    });
  }
  const checkedText = skill.last_checked_at
    ? formatRelativeTime(skill.last_checked_at, locale)
    : t("mySkills.detail.neverChecked");
  rows.push({ label: t("mySkills.detail.lastCheckedLabel"), value: checkedText, title: checkedText });

  const copyPath = async () => {
    try {
      await clipboardWriteText(skill.central_path);
      toast.success(t("mySkills.detail.pathCopied"));
    } catch (error: unknown) {
      toast.error(getErrorMessage(error, t("common.error")));
    }
  };

  const revealPath = () => {
    revealSkillFolder(skill.id).catch((error: unknown) => {
      toast.error(getErrorMessage(error, t("common.error")));
    });
  };

  const iconButton =
    "flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-muted transition-colors outline-none hover:bg-surface-active hover:text-secondary";

  return (
    <div className="mt-2.5 space-y-3 text-[12px]">
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-4 gap-y-1.5">
        {rows.map((row) => (
          <div key={row.label} className="contents">
            <dt className="whitespace-nowrap text-muted">{row.label}</dt>
            <dd
              className={cn("min-w-0 truncate text-right text-secondary", row.mono && "font-mono tabular-nums")}
              title={row.title}
            >
              {row.value}
            </dd>
          </div>
        ))}
      </dl>

      {skill.last_check_error && (
        <p className="line-clamp-3 break-words text-danger" title={skill.last_check_error}>
          {skill.last_check_error}
        </p>
      )}

      {onCheckUpdate && (
        <button
          type="button"
          onClick={onCheckUpdate}
          disabled={checking}
          className="app-button-secondary h-7 w-full gap-1.5 px-2.5 py-0 text-[12px]"
        >
          <RefreshCw className={cn("h-3 w-3", checking && "animate-spin")} />
          {t("mySkills.updateActions.check")}
        </button>
      )}

      {missingLocalSource && (onRelinkSource || onDetachSource) && (
        <div className="flex gap-2">
          {onRelinkSource && (
            <button
              type="button"
              onClick={onRelinkSource}
              disabled={updating}
              className="app-button-secondary h-7 flex-1 px-2.5 py-0 text-[12px]"
            >
              {t("mySkills.updateActions.relink")}
            </button>
          )}
          {onDetachSource && (
            <button
              type="button"
              onClick={onDetachSource}
              disabled={updating}
              className="app-button-secondary h-7 flex-1 px-2.5 py-0 text-[12px]"
            >
              {t("mySkills.updateActions.detachSource")}
            </button>
          )}
        </div>
      )}

      <div className="flex min-w-0 items-center gap-1 rounded-lg bg-bg-secondary py-1.5 pr-1.5 pl-2.5">
        <span className="min-w-0 flex-1 truncate font-mono text-muted" title={skill.central_path}>
          {compactHomePath(skill.central_path)}
        </span>
        <button
          type="button"
          onClick={() => void copyPath()}
          className={iconButton}
          title={t("mySkills.detail.copyPath")}
          aria-label={t("mySkills.detail.copyPath")}
        >
          <Copy className="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          onClick={revealPath}
          className={iconButton}
          title={t("mySkills.detail.revealFolder")}
          aria-label={t("mySkills.detail.revealFolder")}
        >
          <FolderOpen className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}

function BackToMainButton({ mainFilename, onClick }: { mainFilename: string; onClick: () => void }) {
  const { t } = useTranslation();
  const label = t("markdown.panel.backToMain", { name: mainFilename });
  return (
    <button
      type="button"
      onClick={onClick}
      className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-muted transition-colors outline-none hover:bg-surface-hover hover:text-secondary"
      title={label}
      aria-label={label}
    >
      <ArrowLeft className="h-4 w-4" />
    </button>
  );
}

function SkillFileDocument({
  skillId,
  mainFilename,
  files,
  filesFailed,
  openFilePath,
  openFileListed,
  fileContent,
  fileFailed,
  onBack,
  onRelativeLink,
  onSaved,
}: {
  skillId: string;
  mainFilename: string;
  files: SkillFile[] | null;
  filesFailed: boolean;
  openFilePath: string;
  openFileListed: boolean;
  fileContent: SkillFileContent | null;
  fileFailed: boolean;
  onBack: () => void;
  /** Builds the link handler for a document at the given skill-relative path. */
  onRelativeLink: (fromFile: string) => (path: string) => void;
  onSaved: (path: string, contents: string) => void;
}) {
  const { t } = useTranslation();

  if (filesFailed) return <DetailEmptyPaper icon={CloudOff} text={t("mySkills.detail.filesUnavailable")} />;
  if (!files) return <DetailEmptyPaper loading text={t("common.loading")} />;

  let content: ReactNode;
  if (!openFileListed) {
    content = <DetailEmptyState icon={FileX} text={t("mySkills.detail.fileNotFound")} />;
  } else if (fileFailed) {
    content = <DetailEmptyState icon={CloudOff} text={t("mySkills.detail.filesUnavailable")} />;
  } else if (!fileContent) {
    content = <DetailEmptyState loading text={t("common.loading")} />;
  } else if (fileContent.content_kind === "binary") {
    content = <DetailEmptyState icon={Binary} text={t("mySkills.detail.fileBinary")} />;
  } else if (fileContent.content_kind === "too_large") {
    content = <DetailEmptyState icon={FileWarning} text={t("mySkills.detail.fileTooLarge")} />;
  } else {
    return (
      <div className="flex flex-1 flex-col gap-2">
        <div className="app-panel flex min-w-0 items-center gap-2 px-3 py-2 shadow-card">
          <BackToMainButton mainFilename={mainFilename} onClick={onBack} />
          <FilePath path={openFilePath} />
        </div>
        <MarkdownWorkbench
          key={`file:${skillId}:${openFilePath}`}
          documentKey={`library:${skillId}:${openFilePath}`}
          content={fileContent.text ?? ""}
          filename={openFilePath}
          save={(expected, contents) => writeSkillFile(skillId, openFilePath, expected, contents)}
          onSaved={(contents) => onSaved(openFilePath, contents)}
          onRelativeLink={onRelativeLink(openFilePath)}
        />
      </div>
    );
  }

  return (
    <DetailPaper className="p-0">
      <div className="flex min-w-0 items-center gap-2 border-b border-border-faint px-3 py-2">
        <BackToMainButton mainFilename={mainFilename} onClick={onBack} />
        <FilePath path={openFilePath} />
      </div>
      <div className="px-8 py-7">{content}</div>
    </DetailPaper>
  );
}

/** A skill-relative path as one truncating mono string: folder muted, file name brighter. */
function FilePath({ path }: { path: string }) {
  const slash = path.lastIndexOf("/");
  return (
    <span className="min-w-0 flex-1 truncate font-mono text-[12px]" title={path}>
      {slash >= 0 && <span className="text-muted">{path.slice(0, slash + 1)}</span>}
      <span className="text-secondary">{path.slice(slash + 1)}</span>
    </span>
  );
}
