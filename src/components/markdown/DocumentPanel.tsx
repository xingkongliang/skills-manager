import { useMemo, useState } from "react";
import {
  BookOpen,
  ChevronRight,
  CloudOff,
  FileQuestion,
  FileText,
  Folder,
  FolderOpen,
  Loader2,
  Lock,
  PanelLeftClose,
  PanelLeftOpen,
  SquareTerminal,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import type { SkillFile } from "../../lib/tauri";
import { cn } from "../../utils";
import { buildFileTree, type FileTreeNode } from "./documentTree";

export interface DocumentPanelCopy {
  id: string;
  label: string;
  icon: "local" | "library";
  readOnly?: boolean;
  disabled?: boolean;
  active: boolean;
  onSelect: () => void;
}

export interface DocumentPanelFiles {
  /** Primary document name (e.g. "SKILL.md"), pinned first and shown while the list loads. */
  mainFilename: string;
  files: SkillFile[] | null;
  failed: boolean;
  /** Currently selected skill-relative file path, or null when viewing another copy. */
  selectedPath: string | null;
  onSelectFile: (relativePath: string) => void;
}

export interface DocumentPanelProps {
  collapsed: boolean;
  onToggleCollapse: () => void;
  files?: DocumentPanelFiles;
  copies?: DocumentPanelCopy[];
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function CopyIcon({ icon, className }: { icon: DocumentPanelCopy["icon"]; className?: string }) {
  if (icon === "library") return <BookOpen className={className} />;
  return <FileText className={className} />;
}

/** Collapsible left-hand navigator for a skill's files and copies inside DetailSheet. */
export function DocumentPanel({ collapsed, onToggleCollapse, files, copies = [] }: DocumentPanelProps) {
  const { t } = useTranslation();
  const [collapsedDirs, setCollapsedDirs] = useState<Set<string>>(() => new Set());
  const fileList = files?.files ?? null;
  const mainFilename = files?.mainFilename ?? "";

  const tree = useMemo(
    () => (fileList ? buildFileTree(fileList, mainFilename) : []),
    [fileList, mainFilename]
  );

  const toggleDir = (path: string) => {
    setCollapsedDirs((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  if (collapsed) {
    return (
      <nav
        aria-label={t("markdown.panel.title")}
        data-panel-collapsed="true"
        className="flex w-10 shrink-0 flex-col items-center gap-1 border-r border-border-subtle bg-surface py-2.5"
      >
        <button
          type="button"
          onClick={onToggleCollapse}
          aria-expanded={false}
          aria-label={t("markdown.panel.expand")}
          title={t("markdown.panel.expand")}
          className="flex h-7 w-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
        >
          <PanelLeftOpen className="h-4 w-4" />
        </button>

        {(files || copies.length > 0) && <span aria-hidden className="my-1 w-5 border-t border-border-faint" />}

        {files && (
          <button
            type="button"
            onClick={() => files.onSelectFile(files.mainFilename)}
            aria-current={files.selectedPath !== null ? "page" : undefined}
            aria-label={files.selectedPath ?? files.mainFilename}
            title={files.selectedPath ?? files.mainFilename}
            className={cn(
              "flex h-7 w-7 items-center justify-center rounded-md transition-colors",
              files.selectedPath !== null
                ? "bg-surface-active text-primary"
                : "text-muted hover:bg-surface-hover hover:text-secondary"
            )}
          >
            <FileText className="h-3.5 w-3.5" />
          </button>
        )}

        {copies.map((copy) => (
          <button
            key={copy.id}
            type="button"
            disabled={copy.disabled}
            onClick={copy.onSelect}
            aria-current={copy.active ? "page" : undefined}
            aria-label={copy.label}
            title={copy.label}
            className={cn(
              "flex h-7 w-7 items-center justify-center rounded-md transition-colors disabled:opacity-40",
              copy.active
                ? "bg-surface-active text-primary"
                : "text-muted hover:bg-surface-hover hover:text-secondary"
            )}
          >
            <CopyIcon icon={copy.icon} className="h-3.5 w-3.5" />
          </button>
        ))}
      </nav>
    );
  }

  const renderNodes = (nodes: FileTreeNode[], depth: number) =>
    nodes.map((node) => {
      const paddingLeft = 8 + depth * 12;
      if (node.kind === "dir") {
        const open = !collapsedDirs.has(node.path);
        return (
          <div key={`dir:${node.path}`}>
            <button
              type="button"
              onClick={() => toggleDir(node.path)}
              aria-expanded={open}
              style={{ paddingLeft }}
              className="flex w-full min-w-0 items-center gap-1.5 rounded-md py-1 pr-2 text-left text-[12px] text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
            >
              <ChevronRight className={cn("h-3 w-3 shrink-0 transition-transform", open && "rotate-90")} />
              {open ? (
                <FolderOpen className="h-3.5 w-3.5 shrink-0 text-muted" />
              ) : (
                <Folder className="h-3.5 w-3.5 shrink-0 text-muted" />
              )}
              <span className="min-w-0 flex-1 truncate" title={node.path}>
                {node.name}
              </span>
            </button>
            {open && <div>{renderNodes(node.children, depth + 1)}</div>}
          </div>
        );
      }

      const active = files?.selectedPath === node.file.relative_path;
      const Icon = node.file.executable ? SquareTerminal : FileText;
      return (
        <button
          key={`file:${node.file.relative_path}`}
          type="button"
          onClick={() => files?.onSelectFile(node.file.relative_path)}
          aria-current={active ? "page" : undefined}
          style={{ paddingLeft }}
          title={`${node.file.relative_path} (${formatSize(node.file.size)})`}
          className={cn(
            "flex w-full min-w-0 items-center gap-1.5 rounded-md py-1.5 pr-2 text-left text-[12px] transition-colors",
            active
              ? "bg-surface-active font-medium text-primary"
              : "text-secondary hover:bg-surface-hover"
          )}
        >
          <Icon className={cn("h-3.5 w-3.5 shrink-0", active ? "text-primary" : "text-muted")} />
          <span className="min-w-0 flex-1 truncate font-mono">{node.name}</span>
          {node.file.executable && (
            <span
              className="shrink-0 rounded-full bg-surface-hover px-1.5 py-0.5 text-[11px] font-medium text-muted"
              title={t("mySkills.detail.executableHint")}
            >
              {t("mySkills.detail.executable")}
            </span>
          )}
        </button>
      );
    });

  return (
    <nav
      aria-label={t("markdown.panel.title")}
      data-panel-collapsed="false"
      className="flex w-[208px] shrink-0 flex-col border-r border-border-subtle bg-surface"
    >
      <div className="flex items-center justify-between gap-2 border-b border-border-faint px-3 py-2">
        <span className="truncate text-[11px] font-semibold uppercase tracking-[0.08em] text-muted">
          {t("markdown.panel.title")}
        </span>
        <button
          type="button"
          onClick={onToggleCollapse}
          aria-expanded={true}
          aria-label={t("markdown.panel.collapse")}
          title={t("markdown.panel.collapse")}
          className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
        >
          <PanelLeftClose className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-2 py-2.5 scrollbar-hide">
        {files && (
          <section>
            <div className="mb-1 px-2 text-[11px] font-semibold uppercase tracking-[0.08em] text-muted">
              {t("markdown.panel.files")}
            </div>
            {files.failed ? (
              <div className="space-y-1">
                <button
                  type="button"
                  onClick={() => files.onSelectFile(files.mainFilename)}
                  aria-current={files.selectedPath === files.mainFilename ? "page" : undefined}
                  className={cn(
                    "flex w-full min-w-0 items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-[12px] transition-colors",
                    files.selectedPath === files.mainFilename
                      ? "bg-surface-active font-medium text-primary"
                      : "text-secondary hover:bg-surface-hover"
                  )}
                >
                  <FileText className="h-3.5 w-3.5 shrink-0 text-muted" />
                  <span className="min-w-0 flex-1 truncate font-mono">{files.mainFilename}</span>
                </button>
                <div className="flex items-center gap-1.5 px-2 py-1 text-[11px] text-muted">
                  <CloudOff className="h-3 w-3 shrink-0" />
                  <span className="truncate">{t("mySkills.detail.filesUnavailable")}</span>
                </div>
              </div>
            ) : files.files === null ? (
              <div className="space-y-1">
                <button
                  type="button"
                  onClick={() => files.onSelectFile(files.mainFilename)}
                  aria-current={files.selectedPath === files.mainFilename ? "page" : undefined}
                  className={cn(
                    "flex w-full min-w-0 items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-[12px] transition-colors",
                    files.selectedPath === files.mainFilename
                      ? "bg-surface-active font-medium text-primary"
                      : "text-secondary hover:bg-surface-hover"
                  )}
                >
                  <FileText className="h-3.5 w-3.5 shrink-0 text-muted" />
                  <span className="min-w-0 flex-1 truncate font-mono">{files.mainFilename}</span>
                </button>
                <div className="flex items-center gap-1.5 px-2 py-1 text-[11px] text-muted">
                  <Loader2 className="h-3 w-3 shrink-0 animate-spin" />
                  <span>{t("common.loading")}</span>
                </div>
              </div>
            ) : tree.length === 0 ? (
              <div className="flex items-center gap-1.5 px-2 py-1 text-[12px] text-muted">
                <FileQuestion className="h-3.5 w-3.5 shrink-0" />
                <span>{t("mySkills.detail.noFiles")}</span>
              </div>
            ) : (
              <div className="space-y-0.5">{renderNodes(tree, 0)}</div>
            )}
          </section>
        )}

        {copies.length > 0 && (
          <section>
            <div className="mb-1 px-2 text-[11px] font-semibold uppercase tracking-[0.08em] text-muted">
              {t("markdown.panel.copies")}
            </div>
            <div className="space-y-0.5">
              {copies.map((copy) => (
                <button
                  key={copy.id}
                  type="button"
                  disabled={copy.disabled}
                  onClick={copy.onSelect}
                  aria-current={copy.active ? "page" : undefined}
                  title={copy.label}
                  className={cn(
                    "flex w-full min-w-0 items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-[12px] transition-colors disabled:cursor-not-allowed disabled:opacity-50",
                    copy.active
                      ? "bg-surface-active font-medium text-primary"
                      : "text-secondary hover:bg-surface-hover"
                  )}
                >
                  <CopyIcon icon={copy.icon} className={cn("h-3.5 w-3.5 shrink-0", copy.active ? "text-primary" : "text-muted")} />
                  <span className="min-w-0 flex-1 truncate">{copy.label}</span>
                  {copy.readOnly && <Lock className="h-3 w-3 shrink-0 text-muted" />}
                </button>
              ))}
            </div>
          </section>
        )}
      </div>
    </nav>
  );
}
