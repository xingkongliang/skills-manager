import { Suspense, lazy, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertTriangle,
  CloudOff,
  Code2,
  FileDiff,
  GitCompare,
  Lock,
  RotateCcw,
  Save,
  Type,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../../utils";
import { DetailEmptyState, DetailLoadingState } from "../DetailEmptyState";
import { useMarkdownPreferences, type MarkdownViewMode } from "../../hooks/useMarkdownPreferences";
import { MarkdownDiffView } from "./MarkdownDiffView";
import { FrontmatterCard } from "./FrontmatterCard";
import { loadRichMarkdownEditor, loadSourceEditor } from "./markdownEditorModules";
import { isMarkdownPath, parseEditableFrontmatter, splitFrontmatter } from "./markdownSource";
import { useDocumentDraft, type DocumentSaveFn, type DraftStatus } from "./useDocumentDraft";

const SourceEditor = lazy(loadSourceEditor);
const RichMarkdownEditor = lazy(loadRichMarkdownEditor);

export interface DocumentComparison {
  /** Tab label shown in the mode bar, e.g. "vs Library". */
  label: string;
  hint?: string;
  /** Label for the compared baseline document inside the diff view. */
  otherLabel: string;
  /** Label for the current draft inside the diff view. */
  currentLabel?: string;
  content: string | null;
  loading?: boolean;
  unavailable?: ReactNode;
  onActiveChange?: (active: boolean) => void;
}

export interface MarkdownWorkbenchProps {
  /** Drafts use this key to survive closing and reopening the document. */
  documentKey: string;
  content: string;
  filename?: string;
  save?: DocumentSaveFn;
  onSaved?: (contents: string) => void;
  onRelativeLink?: (path: string) => void;
  readOnlyReason?: string;
  comparison?: DocumentComparison;
  /** Saves pending edits when the workbench closes. */
  saveOnClose?: boolean;
  className?: string;
}

interface ModeTab {
  key: MarkdownViewMode;
  icon: typeof Type;
  label: string;
  hint: string;
}

function frontmatterName(text: string): string | null {
  return parseEditableFrontmatter(text).fields.find((field) => field.key === "name")?.value ?? null;
}

/** Shares one draft across Editor, Source, Changes, and Diff modes. */
export function MarkdownWorkbench({
  documentKey,
  content,
  filename,
  save,
  onSaved,
  onRelativeLink,
  readOnlyReason,
  comparison,
  saveOnClose,
  className,
}: MarkdownWorkbenchProps) {
  const { t } = useTranslation();
  const [preferences, setPreferences] = useMarkdownPreferences();
  const markdown = isMarkdownPath(filename);
  const editable = !!save;
  const draft = useDocumentDraft({ documentKey, content, save, onSaved, saveOnClose });
  const [changesBase, setChangesBase] = useState<"opened" | "saved">("opened");

  const hasComparison = !!comparison;
  const comparisonLabel = comparison?.label;
  const comparisonHint = comparison?.hint;

  const modes = useMemo<ModeTab[]>(() => {
    const list: ModeTab[] = [];
    if (markdown) {
      list.push({
        key: "editor",
        icon: Type,
        label: t("markdown.modes.editor"),
        hint: t("markdown.modes.editorHint"),
      });
    }
    list.push({
      key: "source",
      icon: Code2,
      label: t("markdown.modes.source"),
      hint: t("markdown.modes.sourceHint"),
    });
    if (editable) {
      list.push({
        key: "changes",
        icon: GitCompare,
        label: t("markdown.modes.changes"),
        hint: t("markdown.modes.changesHint"),
      });
    }
    if (markdown && hasComparison) {
      list.push({
        key: "diff",
        icon: FileDiff,
        label: comparisonLabel ?? t("markdown.modes.diff"),
        hint: comparisonHint ?? t("markdown.modes.diffHint"),
      });
    }
    return list;
  }, [markdown, editable, hasComparison, comparisonLabel, comparisonHint, t]);

  const [requestedMode, setRequestedMode] = useState<MarkdownViewMode>(() =>
    draft.restoredFromStash ? "changes" : preferences.viewMode
  );
  const mode: MarkdownViewMode = modes.some((m) => m.key === requestedMode) ? requestedMode : modes[0].key;

  const selectMode = (next: MarkdownViewMode) => {
    setRequestedMode(next);
    if (markdown && (next === "editor" || next === "source")) {
      setPreferences({ viewMode: next });
    }
  };

  const diffActive = mode === "diff";

  const comparisonActiveRef = useRef(comparison?.onActiveChange);
  useLayoutEffect(() => {
    comparisonActiveRef.current = comparison?.onActiveChange;
  });

  useEffect(() => {
    comparisonActiveRef.current?.(diffActive);
    return () => {
      if (diffActive) comparisonActiveRef.current?.(false);
    };
  }, [diffActive]);

  const { frontmatter, body } = useMemo(() => splitFrontmatter(draft.text), [draft.text]);
  // The skill name also determines folder names in exports and agent directories.
  const isSkillFile = editable && (filename === undefined || /(^|[/\\])skill\.md$/i.test(filename));
  const savedName = useMemo(() => (isSkillFile ? frontmatterName(draft.savedText) : null), [isSkillFile, draft.savedText]);
  const draftName = isSkillFile ? (frontmatter ? frontmatterName(frontmatter) : null) : null;
  const nameChanged = isSkillFile && savedName !== null && draftName !== savedName;

  // Nested editors handle the save shortcut before this handler.
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.defaultPrevented) return;
    if (editable && e.key.toLowerCase() === "s" && (e.ctrlKey || e.metaKey) && !e.altKey) {
      e.preventDefault();
      draft.saveNow();
    }
  };

  const canCommitOrDiscard = draft.dirty && !draft.saving && draft.conflict === null;

  let bodyContent: ReactNode;
  if (mode === "editor") {
    const lead = /^\n*/.exec(body)?.[0] ?? "";
    const trailingNewline = body.endsWith("\n");
    bodyContent = (
      <div className="flex min-h-0 flex-1 flex-col">
        {(editable || frontmatter) && (
          <FrontmatterCard
            document={draft.text}
            editable={editable}
            onChange={editable ? draft.setText : undefined}
            className="mx-4 mt-3 mb-2"
          />
        )}
        <Suspense fallback={<DetailLoadingState />}>
          <RichMarkdownEditor
            value={body.slice(lead.length)}
            readOnly={!editable}
            className="flex-1"
            onChange={(next) => {
              if (!editable) return;
              const trimmed = next.replace(/^\n+/, "").replace(/\n+$/, "");
              const separator = frontmatter && !frontmatter.endsWith("\n") && (lead || trimmed) ? "\n" : "";
              const ending = trimmed && trailingNewline ? "\n" : "";
              draft.setText(frontmatter + separator + lead + trimmed + ending);
            }}
            onSave={editable ? draft.saveNow : undefined}
            onRelativeLink={onRelativeLink}
          />
        </Suspense>
      </div>
    );
  } else if (mode === "source") {
    bodyContent = (
      <Suspense fallback={<DetailLoadingState />}>
        <SourceEditor
          value={draft.text}
          onChange={draft.setText}
          onSave={draft.saveNow}
          readOnly={!editable}
          filename={filename}
          className="flex-1"
        />
      </Suspense>
    );
  } else if (mode === "changes") {
    const base = changesBase === "opened" ? draft.openedText : draft.savedText;
    bodyContent = (
      <div className="flex-1 p-4">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <div role="tablist" className="app-segmented w-fit">
            {(["opened", "saved"] as const).map((key) => (
              <button
                key={key}
                type="button"
                role="tab"
                aria-selected={changesBase === key}
                onClick={() => setChangesBase(key)}
                className={cn(
                  "app-segmented-button px-2.5 py-1 text-[12px]",
                  changesBase === key && "app-segmented-button-active"
                )}
              >
                {t(key === "opened" ? "markdown.changes.sinceOpened" : "markdown.changes.unsaved")}
              </button>
            ))}
          </div>
          <button
            type="button"
            disabled={!canCommitOrDiscard}
            onClick={draft.discard}
            className="app-button-secondary ml-auto h-7 gap-1.5 px-2.5 py-0 text-[12px]"
          >
            <RotateCcw aria-hidden="true" className="h-3.5 w-3.5" />
            {t("markdown.save.discard")}
          </button>
        </div>
        <MarkdownDiffView
          original={base}
          updated={draft.text}
          originalLabel={t(changesBase === "opened" ? "markdown.changes.openedLabel" : "markdown.changes.savedLabel")}
          updatedLabel={t("markdown.changes.currentLabel")}
          markdown={markdown}
          emptyText={t(changesBase === "opened" ? "markdown.changes.noneSinceOpened" : "markdown.changes.noneUnsaved")}
        />
      </div>
    );
  } else if (comparison) {
    bodyContent = (
      <div className="flex-1 p-4">
        {comparison.loading ? (
          <DetailLoadingState />
        ) : comparison.content !== null ? (
          <MarkdownDiffView
            original={comparison.content}
            updated={draft.text}
            originalLabel={comparison.otherLabel}
            updatedLabel={comparison.currentLabel ?? t("markdown.changes.currentLabel")}
            markdown={markdown}
          />
        ) : (
          comparison.unavailable ?? <DetailEmptyState icon={CloudOff} text={t("mySkills.sourceDiffUnavailable")} />
        )}
      </div>
    );
  }

  return (
    <div className={cn("flex flex-1 flex-col bg-surface", className)} onKeyDown={onKeyDown}>
      <div className="flex flex-wrap items-center gap-2 border-b border-border-faint px-3 py-2">
        <div role="tablist" className="app-segmented w-fit">
          {modes.map(({ key, icon: Icon, label, hint }) => (
            <button
              key={key}
              type="button"
              role="tab"
              aria-selected={mode === key}
              title={hint}
              onClick={() => selectMode(key)}
              className={cn(
                "app-segmented-button flex items-center gap-1.5 px-2.5 py-1 text-[12px]",
                mode === key && "app-segmented-button-active"
              )}
            >
              <Icon className="h-3.5 w-3.5" />
              {label}
              {key === "changes" && draft.text !== draft.openedText && (
                <span className="h-1.5 w-1.5 rounded-full bg-accent-light" />
              )}
            </button>
          ))}
        </div>

        <div className="ml-auto flex items-center gap-1.5">
          {editable ? (
            <>
              <SaveStatus status={draft.status} dirty={draft.dirty} error={draft.error} />
              {mode !== "changes" && (
                <ToolbarIconButton
                  title={t("markdown.save.discard")}
                  disabled={!canCommitOrDiscard}
                  onClick={draft.discard}
                >
                  <RotateCcw className="h-3.5 w-3.5" />
                </ToolbarIconButton>
              )}
              <button
                type="button"
                disabled={!canCommitOrDiscard}
                onClick={draft.saveNow}
                title={t("markdown.save.shortcut")}
                className="inline-flex h-7 items-center gap-1.5 rounded-lg border border-accent bg-accent px-2.5 text-[12px] font-medium text-on-accent transition-colors hover:bg-accent-hover disabled:cursor-not-allowed disabled:opacity-50"
              >
                <Save className="h-3.5 w-3.5" />
                {t("common.save")}
              </button>
            </>
          ) : (
            <span className="app-badge py-0.5 text-[12px]" title={readOnlyReason}>
              <Lock className="h-3 w-3" />
              {t("markdown.readOnly")}
            </span>
          )}
        </div>
      </div>

      {draft.conflict !== null && (
        <div className="flex flex-wrap items-center gap-2 border-b border-border-faint bg-danger-bg px-4 py-2 text-[12px] text-secondary">
          <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-danger" />
          <span className="min-w-0 flex-1">{t("markdown.conflict.message")}</span>
          <button
            type="button"
            disabled={draft.saving}
            onClick={draft.reloadFromDisk}
            className="app-button-secondary px-2.5 py-1 text-[12px] disabled:opacity-50"
          >
            {t("markdown.conflict.reload")}
          </button>
          <button
            type="button"
            disabled={draft.saving}
            onClick={draft.overwrite}
            className="app-button-secondary px-2.5 py-1 text-[12px] disabled:opacity-50"
          >
            {t("markdown.conflict.overwrite")}
          </button>
        </div>
      )}

      {nameChanged && (
        <div className="flex items-center gap-2 border-b border-border-faint bg-amber-500/10 px-4 py-1.5 text-[12px] text-amber-700 dark:text-amber-300">
          <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
          <span className="min-w-0 flex-1">
            {draftName
              ? t("markdown.nameChanged.renamed", { from: savedName, to: draftName })
              : t("markdown.nameChanged.removed", { from: savedName })}
          </span>
        </div>
      )}

      {!editable && readOnlyReason && (
        <div className="flex items-center gap-2 border-b border-border-faint bg-surface-hover px-4 py-1.5 text-[12px] text-secondary">
          <Lock className="h-3.5 w-3.5 shrink-0 text-muted" />
          <span className="min-w-0 flex-1">{readOnlyReason}</span>
        </div>
      )}

      {draft.restoredFromStash && draft.dirty && (
        <div className="border-b border-border-faint bg-bg-secondary px-4 py-1.5 text-[12px] text-secondary">
          {t("markdown.save.restoredDraft")}
        </div>
      )}

      <div className="flex min-h-0 flex-1 flex-col">{bodyContent}</div>
    </div>
  );
}

function ToolbarIconButton({
  title,
  disabled = false,
  onClick,
  children,
}: {
  title: string;
  disabled?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      disabled={disabled}
      onClick={onClick}
      className="flex h-7 w-7 items-center justify-center rounded-md text-muted transition-colors enabled:hover:bg-surface-hover enabled:hover:text-secondary disabled:cursor-not-allowed disabled:opacity-40"
    >
      {children}
    </button>
  );
}

function SaveStatus({ status, dirty, error }: { status: DraftStatus; dirty: boolean; error: string | null }) {
  const { t } = useTranslation();
  const warning = status === "error" || status === "conflict";
  let label: string | undefined;
  if (status === "saving") {
    label = t("markdown.save.saving");
  } else if (status === "error") {
    label = t("markdown.save.failed");
  } else if (status === "conflict") {
    label = t("markdown.save.conflict");
  } else if (dirty) {
    label = t("markdown.save.unsaved");
  }
  return (
    <span
      role="status"
      title={status === "error" ? error ?? undefined : undefined}
      className={cn(
        "inline-flex items-center gap-1 whitespace-nowrap text-[12px]",
        warning ? "text-danger" : "text-muted"
      )}
    >
      {status === "error" && <AlertTriangle aria-hidden="true" className="h-3 w-3" />}
      {label && <span className={warning ? undefined : "sr-only"}>{label}</span>}
    </span>
  );
}
