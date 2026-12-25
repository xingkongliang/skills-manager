import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { cn } from "../utils";
import { diffExceedsBudget } from "../lib/diffBudget";
import { getErrorMessage } from "../lib/error";
import { diffDocuments, type DiffRowKind, type DiffSegment, type DocumentDiff } from "../lib/tauri";

interface DocumentDiffViewerProps {
  original: string;
  updated: string;
  className?: string;
}

type Side = "left" | "right";

function changedOn(type: DiffRowKind, side: Side): boolean {
  if (type === "modified") return true;
  return side === "left" ? type === "removed" : type === "added";
}

function cellTone(type: DiffRowKind, side: Side) {
  if (changedOn(type, side) && side === "left") {
    return {
      lineNoClass: "bg-[#ffd7d5] text-red-900 dark:bg-[#3c1618] dark:text-red-200",
      codeClass: "bg-[#ffebe9] text-red-950 dark:bg-[#2d1013] dark:text-red-50",
      codeStyle: { boxShadow: "inset 3px 0 0 #cf222e" },
      markerClass: "text-red-700 dark:text-red-300",
    };
  }
  if (changedOn(type, side) && side === "right") {
    return {
      lineNoClass: "bg-[#aceebb] text-emerald-900 dark:bg-[#1b4721] dark:text-emerald-200",
      codeClass: "bg-[#dafbe1] text-emerald-950 dark:bg-[#12261e] dark:text-emerald-50",
      codeStyle: { boxShadow: "inset 3px 0 0 #1a7f37" },
      markerClass: "text-emerald-700 dark:text-emerald-300",
    };
  }
  return {
    lineNoClass: "bg-surface-hover text-faint",
    codeClass: "bg-bg-secondary text-secondary",
    codeStyle: undefined,
    markerClass: "text-faint",
  };
}

// The strong tint on the words that changed inside a replaced line, marked up
// as <del> and <ins>; the line's -/+ marker stays. Forced-colors mode drops
// background colours, so there the words get a strike-through or underline.
// A carriage return is invisible, so a changed one shows as ␍.
const REMOVED_WORD_CLASS = "bg-[#ffcecb] no-underline forced-colors:line-through dark:bg-[#7e2a29]";
const ADDED_WORD_CLASS = "bg-[#abf2bc] no-underline forced-colors:underline dark:bg-[#1d572d]";

function showLineEndingChange(text: string): string {
  return text.replace(/\r/g, "␍");
}

function LineText({ content, segments, side }: { content: string; segments: DiffSegment[] | null; side: Side }) {
  if (!segments || !content) return <>{content || " "}</>;
  return (
    <>
      {segments.map((segment, index) =>
        !segment.changed ? (
          segment.text
        ) : side === "left" ? (
          <del key={index} className={REMOVED_WORD_CLASS}>{showLineEndingChange(segment.text)}</del>
        ) : (
          <ins key={index} className={ADDED_WORD_CLASS}>{showLineEndingChange(segment.text)}</ins>
        )
      )}
    </>
  );
}

function DiffCell({
  number,
  content,
  segments,
  type,
  side,
}: {
  number: number | null;
  content: string;
  segments: DiffSegment[] | null;
  type: DiffRowKind;
  side: Side;
}) {
  const tone = cellTone(type, side);
  const marker = changedOn(type, side) ? (side === "left" ? "-" : "+") : " ";

  return (
    <>
      <td
        className={cn("w-14 select-none border-r border-border-subtle px-3 text-right font-mono text-[12px]", tone.lineNoClass)}
      >
        {number ?? ""}
      </td>
      <td
        className={cn("border-r border-border-subtle px-3 font-mono text-[13px] leading-6", tone.codeClass)}
        style={tone.codeStyle}
      >
        <span className={cn("mr-3 inline-block w-3 select-none text-center font-semibold", tone.markerClass)}>
          {marker}
        </span>
        <span className="whitespace-pre-wrap break-words">
          <LineText content={content} segments={segments} side={side} />
        </span>
      </td>
    </>
  );
}

/** A fast diff renders without a "Comparing..." flash; a slow one shows it
 * after this long. */
const COMPUTING_NOTICE_DELAY_MS = 200;

type Outcome = { status: "done"; diff: DocumentDiff } | { status: "failed"; error: unknown };

/** Which texts a result or a slow notice belongs to. Compared by value, so a
 * result is never shown as current for texts it was not computed from. */
type Texts = { original: string; updated: string };

function isFor(tagged: Texts | null, original: string, updated: string): boolean {
  return tagged !== null && tagged.original === original && tagged.updated === updated;
}

function OutcomeView({ outcome, className }: { outcome: Outcome; className?: string }) {
  const { t } = useTranslation();

  if (outcome.status === "failed") {
    return (
      <div className={cn("px-4 py-4 text-[12px] text-red-700 dark:text-red-300", className)} role="alert">
        {t("common.diffFailed", { error: getErrorMessage(outcome.error, t("common.error")) })}
      </div>
    );
  }

  const { too_large: tooLarge, alignment_cut_short: cutShort, hunks } = outcome.diff;

  if (tooLarge) {
    return <div className={cn("px-4 py-4 text-[12px] text-muted", className)}>{t("common.diffTooLarge")}</div>;
  }

  if (hunks.length === 0) {
    return (
      <div className={cn("rounded-xl border border-border-subtle bg-bg-secondary px-4 py-6 text-center", className)}>
        <div className="text-[13px] font-medium text-secondary">{t("common.noContentChanges")}</div>
      </div>
    );
  }

  return (
    <div className={cn("space-y-4", className)}>
      {cutShort ? (
        <p className="px-1 text-[12px] text-muted" role="note">
          {t("common.diffAlignmentCutShort")}
        </p>
      ) : null}
      {hunks.map((hunk, hunkIndex) => (
        <div key={hunkIndex} className="overflow-hidden rounded-xl border border-border-subtle bg-bg-secondary">
          <div className="grid grid-cols-2 border-b border-border-subtle bg-[#ddf4ff] dark:bg-[#0c2d40]">
            <div className="border-r border-border-subtle px-3 py-2 font-mono text-[11px] text-sky-800 dark:text-sky-300">
              @@ -{hunk.left_start},{hunk.left_count}
            </div>
            <div className="px-3 py-2 font-mono text-[11px] text-sky-800 dark:text-sky-300">
              @@ +{hunk.right_start},{hunk.right_count}
            </div>
          </div>

          <div className="overflow-x-auto">
            <table className="min-w-full border-collapse">
              <tbody>
                {hunk.rows.map((row, index) => (
                  <tr key={index} className="border-b border-border-subtle/80 last:border-b-0">
                    <DiffCell
                      number={row.left_number}
                      content={row.left_content}
                      segments={row.left_segments}
                      type={row.kind}
                      side="left"
                    />
                    <DiffCell
                      number={row.right_number}
                      content={row.right_content}
                      segments={row.right_segments}
                      type={row.kind}
                      side="right"
                    />
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      ))}
    </div>
  );
}

export function DocumentDiffViewer({ original, updated, className }: DocumentDiffViewerProps) {
  const { t } = useTranslation();
  // The same size check as the command's: a pair too large to render is not
  // sent to it at all.
  const tooLarge = useMemo(() => diffExceedsBudget(original, updated), [original, updated]);
  const [settled, setSettled] = useState<(Texts & { outcome: Outcome }) | null>(null);
  const [slow, setSlow] = useState<Texts | null>(null);

  useEffect(() => {
    if (tooLarge) return;
    let current = true;
    diffDocuments(original, updated).then(
      (diff) => {
        if (current) setSettled({ original, updated, outcome: { status: "done", diff } });
      },
      (error: unknown) => {
        if (current) setSettled({ original, updated, outcome: { status: "failed", error } });
      }
    );
    const timer = setTimeout(() => {
      if (current) setSlow({ original, updated });
    }, COMPUTING_NOTICE_DELAY_MS);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [original, updated, tooLarge]);

  if (tooLarge) {
    return <div className={cn("px-4 py-4 text-[12px] text-muted", className)}>{t("common.diffTooLarge")}</div>;
  }

  const fresh = isFor(settled, original, updated);
  let notice: ReactNode = null;
  if (!fresh && isFor(slow, original, updated)) {
    notice = <div className="px-4 py-4 text-[12px] text-muted">{t("common.diffComputing")}</div>;
  }

  // Until the diff of these texts arrives, the previous one stays on screen,
  // marked busy; only the first load is blank.
  return (
    <div aria-busy={fresh ? undefined : "true"}>
      {notice}
      {settled ? <OutcomeView outcome={settled.outcome} className={className} /> : null}
    </div>
  );
}
