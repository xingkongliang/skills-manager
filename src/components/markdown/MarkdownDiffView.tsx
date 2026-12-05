import { Fragment, useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { ChevronRight, ChevronsUpDown, WrapText } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "../../utils";
import { SegmentedTabs } from "../SegmentedTabs";
import { SkillMarkdown } from "../SkillMarkdown";
import {
  diffMarkdownBlocks,
  diffMarkdownLines,
  withDefinitions,
  type BlockDiff,
  type BlockDiffItem,
  type DiffGap,
  type DiffRow,
  type LineDiff,
  type WordSegment,
} from "../../lib/markdownDiff";

export interface MarkdownDiffViewProps {
  original: string;
  updated: string;
  originalLabel?: string;
  updatedLabel?: string;
  markdown?: boolean;
  className?: string;
  emptyText?: string;
}

type DiffMode = "source" | "rendered";
type DiffLayout = "split" | "unified";

interface DiffPreference {
  mode: DiffMode;
  layout: DiffLayout;
  wrap: boolean;
}

const STORAGE_KEY = "skills-manager.diffView";
const DEFAULT_PREFERENCE: DiffPreference = { mode: "source", layout: "split", wrap: true };

function readPreference(): DiffPreference {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored) {
      const parsed = JSON.parse(stored) as Partial<DiffPreference>;
      return {
        mode: parsed.mode === "rendered" ? "rendered" : "source",
        layout: parsed.layout === "unified" ? "unified" : "split",
        wrap: typeof parsed.wrap === "boolean" ? parsed.wrap : true,
      };
    }
  } catch {
    // Keep the view usable when browser storage is unavailable or holds junk.
  }
  return DEFAULT_PREFERENCE;
}

const preferenceListeners = new Set<(preference: DiffPreference) => void>();

function useDiffPreference() {
  const [preference, setPreference] = useState<DiffPreference>(readPreference);

  useEffect(() => {
    preferenceListeners.add(setPreference);
    return () => {
      preferenceListeners.delete(setPreference);
    };
  }, []);

  const update = useCallback(
    (patch: Partial<DiffPreference>) => {
      const next = { ...preference, ...patch };
      try {
        localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
      } catch {
        // The selection still applies to the open diffs.
      }
      setPreference(next);
      for (const listener of preferenceListeners) listener(next);
    },
    [preference]
  );

  return [preference, update] as const;
}

const MONO = "font-mono text-[12px] leading-5";

function Segments({ segments, side }: { segments: WordSegment[]; side: "old" | "new" }) {
  return (
    <>
      {segments.map((segment, index) =>
        segment.kind === "equal" ? (
          <Fragment key={index}>{segment.text}</Fragment>
        ) : (
          <span key={index} className={side === "old" ? "bg-diff-del-word" : "bg-diff-add-word"}>
            {segment.text}
          </span>
        )
      )}
    </>
  );
}

interface PaneLine {
  key: string;
  tone: "context" | "added" | "removed" | "none";
  numbers: Array<number | null>;
  text: string;
  segments?: WordSegment[];
}

const LINE_TONE: Record<PaneLine["tone"], { gutter: string; code: string; marker: string; sign: string }> = {
  context: { gutter: "text-faint", code: "text-secondary", marker: "text-faint", sign: " " },
  added: { gutter: "bg-diff-add-gutter text-tertiary", code: "bg-diff-add text-primary", marker: "text-diff-add-text", sign: "+" },
  removed: { gutter: "bg-diff-del-gutter text-tertiary", code: "bg-diff-del text-primary", marker: "text-diff-del-text", sign: "-" },
  none: { gutter: "bg-bg-secondary", code: "bg-bg-secondary", marker: "", sign: "" },
};

function WrappedCell({ line, digits, className }: { line: PaneLine; digits: number; className?: string }) {
  const tone = LINE_TONE[line.tone];
  return (
    <div className={cn("flex min-h-5 min-w-0", className)}>
      <div className={cn("flex shrink-0 select-none border-r border-border-subtle", tone.gutter)}>
        {line.numbers.map((number, index) => (
          <span key={index} className="px-2 text-right" style={{ width: `${digits + 2}ch` }}>
            {number ?? ""}
          </span>
        ))}
      </div>
      <div className={cn("flex min-w-0 flex-1", tone.code)} data-line-tone={line.tone}>
        <span className={cn("w-6 shrink-0 select-none text-center", tone.marker)}>{tone.sign}</span>
        <span className="min-w-0 flex-1 whitespace-pre-wrap break-words pr-3 [overflow-wrap:anywhere]">
          {line.segments ? (
            <Segments segments={line.segments} side={line.tone === "removed" ? "old" : "new"} />
          ) : (
            line.text
          )}
        </span>
      </div>
    </div>
  );
}

function Pane({ lines, digits }: { lines: PaneLine[]; digits: number }) {
  return (
    <div className={cn("flex min-w-0", MONO)}>
      <div className="flex shrink-0 select-none flex-col border-r border-border-subtle">
        {lines.map((line) => (
          <div key={line.key} className={cn("flex h-5", LINE_TONE[line.tone].gutter)}>
            {line.numbers.map((number, index) => (
              <span key={index} className="px-2 text-right" style={{ width: `${digits + 2}ch` }}>
                {number ?? ""}
              </span>
            ))}
          </div>
        ))}
      </div>
      <div className="min-w-0 flex-1 overflow-x-auto">
        <div className="w-max min-w-full">
          {lines.map((line) => {
            const tone = LINE_TONE[line.tone];
            return (
              <div key={line.key} className={cn("h-5 whitespace-pre pr-4", tone.code)} data-line-tone={line.tone}>
                <span className={cn("inline-block w-6 select-none text-center", tone.marker)}>{tone.sign}</span>
                {line.segments ? (
                  <Segments segments={line.segments} side={line.tone === "removed" ? "old" : "new"} />
                ) : (
                  line.text
                )}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function splitLines(rows: DiffRow[], offset: number): { left: PaneLine[]; right: PaneLine[] } {
  const left: PaneLine[] = [];
  const right: PaneLine[] = [];
  rows.forEach((row, index) => {
    const key = String(offset + index);
    left.push(
      row.oldText == null
        ? { key, tone: "none", numbers: [null], text: "" }
        : {
            key,
            tone: row.kind === "context" ? "context" : "removed",
            numbers: [row.oldNumber],
            text: row.oldText,
            segments: row.oldSegments,
          }
    );
    right.push(
      row.newText == null
        ? { key, tone: "none", numbers: [null], text: "" }
        : {
            key,
            tone: row.kind === "context" ? "context" : "added",
            numbers: [row.newNumber],
            text: row.newText,
            segments: row.newSegments,
          }
    );
  });
  return { left, right };
}

function unifiedLines(rows: DiffRow[], offset: number): PaneLine[] {
  const lines: PaneLine[] = [];
  let index = 0;
  while (index < rows.length) {
    const row = rows[index];
    if (row.kind === "context") {
      lines.push({ key: `${offset + index}`, tone: "context", numbers: [row.oldNumber, row.newNumber], text: row.oldText ?? "" });
      index += 1;
      continue;
    }
    let end = index;
    while (end < rows.length && rows[end].kind !== "context") end += 1;
    const run = rows.slice(index, end);
    run.forEach((changed, i) => {
      if (changed.oldText != null) {
        lines.push({
          key: `${offset + index + i}-old`,
          tone: "removed",
          numbers: [changed.oldNumber, null],
          text: changed.oldText,
          segments: changed.oldSegments,
        });
      }
    });
    run.forEach((changed, i) => {
      if (changed.newText != null) {
        lines.push({
          key: `${offset + index + i}-new`,
          tone: "added",
          numbers: [null, changed.newNumber],
          text: changed.newText,
          segments: changed.newSegments,
        });
      }
    });
    index = end;
  }
  return lines;
}

type VisibleRun = { type: "rows"; start: number; end: number } | { type: "gap"; gap: DiffGap };

function visibleRuns(diff: LineDiff, expanded: ReadonlySet<number>): VisibleRun[] {
  const runs: VisibleRun[] = [];
  for (const section of diff.sections) {
    if (section.type === "gap" && !expanded.has(section.start)) {
      runs.push({ type: "gap", gap: section });
      continue;
    }
    const last = runs[runs.length - 1];
    if (last?.type === "rows" && last.end === section.start) last.end = section.end;
    else runs.push({ type: "rows", start: section.start, end: section.end });
  }
  return runs;
}

function GapRow({ gap, onExpand }: { gap: DiffGap; onExpand: () => void }) {
  const { t } = useTranslation();
  const count = gap.end - gap.start;
  return (
    <button
      type="button"
      onClick={onExpand}
      className="flex h-8 w-full items-center gap-2 border-y border-border-subtle bg-bg-secondary px-3 text-left text-[12px] text-muted transition-colors first:border-t-0 last:border-b-0 hover:bg-surface-hover hover:text-secondary"
    >
      <ChevronsUpDown className="h-3.5 w-3.5 shrink-0" />
      {t("diffView.showUnchanged", { count })}
    </button>
  );
}

function SourceDiff({
  diff,
  layout,
  wrap = true,
  originalLabel,
  updatedLabel,
  nested = false,
}: {
  diff: LineDiff;
  layout: DiffLayout;
  wrap?: boolean;
  originalLabel?: string;
  updatedLabel?: string;
  nested?: boolean;
}) {
  const [expandedState, setExpandedState] = useState<{ diff: LineDiff; starts: ReadonlySet<number> } | null>(null);
  const expanded = expandedState?.diff === diff ? expandedState.starts : new Set<number>();
  const expand = (start: number) => setExpandedState({ diff, starts: new Set([...expanded, start]) });

  const digits = String(Math.max(diff.rows.length, 1)).length;
  const runs = visibleRuns(diff, expanded);

  return (
    <div
      {...(nested ? { "data-diff-part": "source" } : { "data-diff-body": "source" })}
      data-layout={layout}
      data-wrap={wrap ? "true" : "false"}
    >
      {layout === "split" && (originalLabel || updatedLabel) && (
        <div className="grid grid-cols-2 border-b border-border-subtle text-[12px] font-medium text-muted">
          <div className="truncate border-r border-border-subtle px-3 py-1.5">{originalLabel}</div>
          <div className="truncate px-3 py-1.5">{updatedLabel}</div>
        </div>
      )}
      {layout === "unified" && (originalLabel || updatedLabel) && (
        <div className="flex min-w-0 items-center gap-3 border-b border-border-subtle px-3 py-1.5 text-[12px] font-medium text-muted">
          <span className="truncate">
            <span className="mr-1 font-mono text-diff-del-text">−</span>
            {originalLabel}
          </span>
          <span className="truncate">
            <span className="mr-1 font-mono text-diff-add-text">+</span>
            {updatedLabel}
          </span>
        </div>
      )}
      {runs.map((run) => {
        if (run.type === "gap") {
          return <GapRow key={`gap-${run.gap.start}`} gap={run.gap} onExpand={() => expand(run.gap.start)} />;
        }
        const rows = diff.rows.slice(run.start, run.end);
        if (layout === "unified") {
          const lines = unifiedLines(rows, run.start);
          if (wrap) {
            return (
              <div key={`rows-${run.start}`} className={MONO}>
                {lines.map((line) => (
                  <WrappedCell key={line.key} line={line} digits={digits} />
                ))}
              </div>
            );
          }
          return <Pane key={`rows-${run.start}`} lines={lines} digits={digits} />;
        }
        const { left, right } = splitLines(rows, run.start);
        if (wrap) {
          return (
            <div key={`rows-${run.start}`} className={MONO}>
              {left.map((leftLine, index) => (
                <div key={leftLine.key} className="grid grid-cols-2">
                  <WrappedCell line={leftLine} digits={digits} className="border-r border-border-subtle" />
                  <WrappedCell line={right[index]} digits={digits} />
                </div>
              ))}
            </div>
          );
        }
        return (
          <div key={`rows-${run.start}`} className="grid grid-cols-2">
            <div className="min-w-0 border-r border-border-subtle">
              <Pane lines={left} digits={digits} />
            </div>
            <div className="min-w-0">
              <Pane lines={right} digits={digits} />
            </div>
          </div>
        );
      })}
    </div>
  );
}

const BLOCK_MARKDOWN = "max-w-none [&>*:first-child]:mt-0 [&>*:last-child]:mb-0";

function RenderedMarkdown({ content }: { content: string }) {
  return <SkillMarkdown content={content} className={BLOCK_MARKDOWN} />;
}

function ChangedBlock({ item, definitions }: { item: BlockDiffItem; definitions: BlockDiff["definitions"] }) {
  const { t } = useTranslation();
  const [showPrevious, setShowPrevious] = useState(false);
  return (
    <div className="border-l-2 border-diff-change-bar bg-diff-change" data-block-kind="changed">
      <div className="flex justify-end px-3 pt-1.5">
        <button
          type="button"
          aria-expanded={showPrevious}
          onClick={() => setShowPrevious((open) => !open)}
          className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[12px] font-medium text-muted transition-colors hover:bg-surface-hover hover:text-secondary"
        >
          <ChevronRight className={cn("h-3 w-3 transition-transform", showPrevious && "rotate-90")} />
          {showPrevious ? t("diffView.hidePrevious") : t("diffView.showPrevious")}
        </button>
      </div>
      {showPrevious && (
        <div className="mx-3 mb-2 border-l-2 border-diff-del-bar bg-diff-del px-4 py-2 opacity-70" data-block-kind="previous">
          <span className="sr-only">{t("diffView.removed")}</span>
          <RenderedMarkdown content={withDefinitions(item.before ?? "", definitions.before)} />
        </div>
      )}
      <div className="px-4 pb-2">
        <span className="sr-only">{t("diffView.changed")}</span>
        <RenderedMarkdown content={withDefinitions(item.after ?? "", definitions.after)} />
      </div>
    </div>
  );
}

function RenderedBlock({ item, definitions }: { item: BlockDiffItem; definitions: BlockDiff["definitions"] }) {
  const { t } = useTranslation();
  if (item.kind === "changed") return <ChangedBlock item={item} definitions={definitions} />;
  if (item.kind === "added") {
    return (
      <div className="border-l-2 border-diff-add-bar bg-diff-add px-4 py-2" data-block-kind="added">
        <span className="sr-only">{t("diffView.added")}</span>
        <RenderedMarkdown content={withDefinitions(item.after ?? "", definitions.after)} />
      </div>
    );
  }
  if (item.kind === "removed") {
    return (
      <div className="border-l-2 border-diff-del-bar bg-diff-del px-4 py-2 opacity-70" data-block-kind="removed">
        <span className="sr-only">{t("diffView.removed")}</span>
        <RenderedMarkdown content={withDefinitions(item.before ?? "", definitions.before)} />
      </div>
    );
  }
  return (
    <div className="border-l-2 border-transparent px-4 py-2" data-block-kind="equal">
      <RenderedMarkdown content={withDefinitions(item.after ?? "", definitions.after)} />
    </div>
  );
}

function PropertiesChanged({ before, after }: { before: string; after: string }) {
  const { t } = useTranslation();
  const diff = useMemo(() => diffMarkdownLines(before, after, { context: Number.MAX_SAFE_INTEGER }), [before, after]);
  return (
    <div className="border-l-2 border-diff-change-bar bg-diff-change px-4 py-2" data-block-kind="properties">
      <div className="mb-2 text-[12px] font-medium text-tertiary">{t("diffView.propertiesChanged")}</div>
      {diff.kind === "lines" && (
        <div className="overflow-hidden rounded-lg border border-border-subtle bg-surface">
          <SourceDiff diff={diff} layout="unified" nested />
        </div>
      )}
    </div>
  );
}

function RenderedDiff({ diff }: { diff: BlockDiff }) {
  return (
    <div className="space-y-1 px-2 py-3" data-diff-body="rendered">
      {diff.frontmatter?.changed && <PropertiesChanged before={diff.frontmatter.before} after={diff.frontmatter.after} />}
      {diff.items.map((item, index) => (
        <RenderedBlock key={index} item={item} definitions={diff.definitions} />
      ))}
    </div>
  );
}

function Summary({ additions, deletions }: { additions: number; deletions: number }) {
  const { t } = useTranslation();
  return (
    <div
      className="ml-auto flex items-center gap-2 font-mono text-[12px]"
      aria-label={t("diffView.summary", { additions, deletions })}
    >
      <span className="text-diff-add-text">+{additions}</span>
      <span className="text-diff-del-text">−{deletions}</span>
    </div>
  );
}

function Panel({ className, children }: { className?: string; children: ReactNode }) {
  return <div className={cn("app-panel overflow-hidden", className)}>{children}</div>;
}

/** Displays a text diff or a rendered Markdown diff between two documents. */
export function MarkdownDiffView({
  original,
  updated,
  originalLabel,
  updatedLabel,
  markdown = true,
  className,
  emptyText,
}: MarkdownDiffViewProps) {
  const { t } = useTranslation();
  const [preference, setPreference] = useDiffPreference();
  const mode: DiffMode = markdown ? preference.mode : "source";

  const lineDiff = useMemo(() => diffMarkdownLines(original, updated), [original, updated]);
  const blockDiff = useMemo(
    () => (mode === "rendered" && lineDiff.kind === "lines" && !lineDiff.identical ? diffMarkdownBlocks(original, updated) : null),
    [mode, lineDiff, original, updated]
  );

  if (lineDiff.kind === "tooLarge") {
    return (
      <Panel className={className}>
        <div className="px-4 py-4 text-[12px] text-muted">{t("common.diffTooLarge")}</div>
      </Panel>
    );
  }

  if (lineDiff.identical) {
    const message = original === updated ? (emptyText ?? t("diffView.noDifferences")) : t("diffView.lineEndingsOnly");
    return (
      <Panel className={className}>
        <div className="px-4 py-6 text-center text-[13px] font-medium text-secondary">{message}</div>
      </Panel>
    );
  }

  return (
    <Panel className={className}>
      <div className="flex flex-wrap items-center gap-2 border-b border-border-subtle px-3 py-2">
        {markdown && (
          <SegmentedTabs<DiffMode>
            tabs={[
              { key: "source", label: t("diffView.source") },
              { key: "rendered", label: t("diffView.rendered") },
            ]}
            value={mode}
            onChange={(next) => setPreference({ mode: next })}
          />
        )}
        {mode === "source" && (
          <>
            <SegmentedTabs<DiffLayout>
              tabs={[
                { key: "split", label: t("diffView.split") },
                { key: "unified", label: t("diffView.unified") },
              ]}
              value={preference.layout}
              onChange={(next) => setPreference({ layout: next })}
            />
            <button
              type="button"
              aria-pressed={preference.wrap}
              title={t("diffView.wrap")}
              onClick={() => setPreference({ wrap: !preference.wrap })}
              className={cn(
                "inline-flex h-7 items-center gap-1.5 rounded-lg border border-border-subtle px-2 text-[12px] transition-colors",
                preference.wrap
                  ? "bg-surface-active text-primary"
                  : "bg-surface text-muted hover:bg-surface-hover hover:text-secondary"
              )}
            >
              <WrapText className="h-3.5 w-3.5" />
              {t("diffView.wrap")}
            </button>
          </>
        )}
        <Summary additions={lineDiff.additions} deletions={lineDiff.deletions} />
      </div>
      {mode === "rendered" && blockDiff?.kind === "blocks" ? (
        <RenderedDiff diff={blockDiff} />
      ) : mode === "rendered" ? (
        <div className="px-4 py-4 text-[12px] text-muted">{t("common.diffTooLarge")}</div>
      ) : (
        <SourceDiff
          diff={lineDiff}
          layout={preference.layout}
          wrap={preference.wrap}
          originalLabel={originalLabel ?? t("diffView.original")}
          updatedLabel={updatedLabel ?? t("diffView.updated")}
        />
      )}
    </Panel>
  );
}
