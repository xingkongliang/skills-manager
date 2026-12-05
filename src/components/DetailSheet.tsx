import { createPortal } from "react-dom";
import { ChevronLeft, X } from "lucide-react";
import { useContext, useEffect, useId, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { SidebarWidthContext } from "../context/SidebarWidthContext";
import { useSidebarWidth, useWindowWidth } from "../hooks/useSidebarWidth";
import { IS_MACOS } from "../lib/platform";
import { cn } from "../utils";
import { SidebarResizeHandle } from "./SidebarResizeHandle";
import { DocumentPanel, type DocumentPanelProps } from "./markdown/DocumentPanel";
import { preloadMarkdownEditor } from "./markdown/markdownEditorModules";

const DEFAULT_FILES_WIDTH = 208;
const DEFAULT_DETAILS_WIDTH = 300;
const DEFAULT_RAIL_WIDTH = 240;
const MIN_EDITOR_WIDTH = 320;

interface DetailSheetProps {
  open: boolean;
  title: ReactNode;
  actions?: ReactNode;
  subtitle?: ReactNode;
  navigation?: DocumentPanelProps;
  /** Right column; omitted means a single column. */
  aside?: ReactNode;
  /**
   * Turns the sheet into a page: no backdrop, and a back link with this label
   * in place of the close button. Escape still calls `onClose`.
   */
  backLabel?: string;
  /** Left column that replaces `navigation`, such as a list of sibling items. */
  rail?: { content: ReactNode; collapsed: boolean; label: string };
  /** Moves to the previous (-1) or next (1) item: J/K outside text fields, Ctrl+PageUp/PageDown, or ⌘⇧[ / ⌘⇧]. */
  onStep?: (delta: -1 | 1) => void;
  onClose: () => void;
  /** Main column. */
  children: ReactNode;
}

export function DetailSheet({
  open,
  title,
  actions,
  subtitle,
  navigation,
  aside,
  backLabel,
  rail,
  onStep,
  onClose,
  children,
}: DetailSheetProps) {
  const { t } = useTranslation();
  const sheetRef = useRef<HTMLDivElement>(null);
  const filesId = useId();
  const detailsId = useId();
  const sidebarWidth = useContext(SidebarWidthContext);
  const windowWidth = useWindowWidth();
  const [preferredFilesWidth, setFilesWidth, saveFilesWidth] = useSidebarWidth("files", DEFAULT_FILES_WIDTH);
  const [preferredDetailsWidth, setDetailsWidth, saveDetailsWidth] = useSidebarWidth("details", DEFAULT_DETAILS_WIDTH);
  const [preferredRailWidth, setRailWidth, saveRailWidth] = useSidebarWidth("skillRail", DEFAULT_RAIL_WIDTH);
  const hasLeft = !!rail || !!navigation;
  const filesExpanded = rail ? !rail.collapsed : navigation?.collapsed === false;
  const minFilesWidth = filesExpanded ? (rail ? 176 : 144) : hasLeft ? 40 : 0;
  const minDetailsWidth = aside ? 224 : 0;
  const extraWidth = Math.max(0, windowWidth - sidebarWidth - MIN_EDITOR_WIDTH - minFilesWidth - minDetailsWidth - 1);
  const filesExtra = filesExpanded ? (aside ? Math.floor(extraWidth * 0.45) : extraWidth) : 0;
  const maxFilesWidth = Math.min(440, minFilesWidth + filesExtra);
  const maxDetailsWidth = Math.min(540, minDetailsWidth + extraWidth - filesExtra);
  const defaultLeftWidth = rail ? DEFAULT_RAIL_WIDTH : DEFAULT_FILES_WIDTH;
  const filesWidth = Math.min(maxFilesWidth, Math.max(minFilesWidth, rail ? preferredRailWidth : preferredFilesWidth));
  const detailsWidth = Math.min(maxDetailsWidth, Math.max(minDetailsWidth, preferredDetailsWidth));

  useEffect(() => {
    if (open) preloadMarkdownEditor();
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing) return;
      const delta = onStep ? stepFromKey(e) : null;
      if (e.key !== "Escape" && delta === null) return;
      const sheet = sheetRef.current;
      if (!sheet) return;
      const rect = sheet.getBoundingClientRect();
      // Leave Escape to any dialog covering the detail sheet.
      const topElement = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
      if (!topElement || !sheet.contains(topElement)) return;
      e.preventDefault();
      if (delta !== null) onStep?.(delta);
      else onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose, onStep]);

  if (!open) return null;

  // Reserve space for the macOS drag bar. The header stays put because the
  // sheet is a flex column with the columns scrolling inside it: no sticky,
  // transform or backdrop-filter here (Monterey WKWebView blanks on those).
  return createPortal(
    <div
      ref={sheetRef}
      className={cn("fixed right-0 bottom-0 z-40 isolate", IS_MACOS ? "top-[28px]" : "top-0")}
      style={{ left: sidebarWidth }}
    >
      {!backLabel && (
        <div
          className={
            IS_MACOS
              ? "absolute inset-0 z-0 bg-black/65"
              : "absolute inset-0 z-0 bg-black/40 dark:bg-black/70"
          }
          onClick={onClose}
        />
      )}
      <div className="absolute inset-0 z-10 flex min-h-0 flex-col overflow-hidden border-l border-border-subtle bg-surface">
        <header className={cn("flex shrink-0 items-center border-b border-border-subtle py-1.5 pr-4", backLabel ? "gap-1.5 pl-2" : "gap-4 pl-4")}>
          {backLabel && (
            <button
              type="button"
              onClick={onClose}
              title={`${backLabel} (Esc)`}
              className="inline-flex h-7 shrink-0 items-center gap-0.5 rounded-md pr-2 pl-1 text-[13px] text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
            >
              <ChevronLeft className="h-4 w-4" />
              {backLabel}
            </button>
          )}
          {backLabel && <span aria-hidden className="text-[13px] text-faint">/</span>}
          <div className="flex min-w-0 flex-1 items-baseline gap-3">
            <h2 className={cn("truncate text-[16px] font-medium leading-6 tracking-[-0.02em] text-primary", subtitle ? "max-w-[60%]" : undefined)}>{title}</h2>
            {subtitle ? <div className="truncate text-[12px] text-muted">{subtitle}</div> : null}
          </div>
          <div className={cn("flex shrink-0 items-center gap-1.5", backLabel && "ml-2.5")}>
            {actions}
            {!backLabel && (
              <button
                type="button"
                onClick={onClose}
                aria-label={t("whatsNew.close")}
                className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
              >
                <X className="h-4 w-4" />
              </button>
            )}
          </div>
        </header>
        <div className="flex min-h-0 flex-1">
          {hasLeft && (
            <div className="relative flex min-w-0 shrink-0" style={{ width: filesWidth }}>
              {rail ? (
                <nav id={filesId} aria-label={rail.label} className="flex w-full min-w-0">
                  {rail.content}
                </nav>
              ) : navigation ? (
                <DocumentPanel {...navigation} id={filesId} />
              ) : null}
              {filesExpanded && (
                <SidebarResizeHandle
                  label={rail ? t("sidebar.resizeRail") : t("sidebar.resizeFiles")}
                  controls={filesId}
                  edge="right"
                  width={filesWidth}
                  minWidth={minFilesWidth}
                  maxWidth={maxFilesWidth}
                  defaultWidth={defaultLeftWidth}
                  onResize={rail ? setRailWidth : setFilesWidth}
                  onCommit={rail ? saveRailWidth : saveFilesWidth}
                />
              )}
            </div>
          )}
          <div className="flex min-w-0 flex-1 flex-col overflow-y-auto scrollbar-hide">
            <div className="flex min-h-full w-full flex-1 flex-col">{children}</div>
          </div>
          {aside ? (
            <div className="relative flex min-w-0 shrink-0" style={{ width: detailsWidth }}>
              <SidebarResizeHandle
                label={t("sidebar.resizeDetails")}
                controls={detailsId}
                edge="left"
                width={detailsWidth}
                minWidth={minDetailsWidth}
                maxWidth={maxDetailsWidth}
                defaultWidth={DEFAULT_DETAILS_WIDTH}
                onResize={setDetailsWidth}
                onCommit={saveDetailsWidth}
              />
              <aside id={detailsId} className="w-full overflow-y-auto border-l border-border-subtle bg-surface scrollbar-hide">
                {aside}
              </aside>
            </div>
          ) : null}
        </div>
      </div>
    </div>,
    document.body
  );
}

function isTextTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable || target.closest(".cm-editor")) return true;
  return target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT";
}

/** -1 or 1 for a previous/next shortcut, otherwise null. */
function stepFromKey(e: KeyboardEvent): -1 | 1 | null {
  if (e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
    if (e.key === "PageUp") return -1;
    if (e.key === "PageDown") return 1;
  }
  if ((e.metaKey || e.ctrlKey) && e.shiftKey && !e.altKey) {
    if (e.code === "BracketLeft") return -1;
    if (e.code === "BracketRight") return 1;
  }
  if (!e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && !isTextTarget(e.target)) {
    const key = e.key.toLowerCase();
    if (key === "k") return -1;
    if (key === "j") return 1;
  }
  return null;
}
