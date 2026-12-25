//! The side-by-side document diff: which lines changed, which removed line
//! sits beside which added line, and which words changed inside a pair. A
//! pure function of the two texts; the view only renders what it returns.

mod budget;
mod intra_line;

use std::time::Instant;

use serde::Serialize;
use similar::{capture_diff_slices_deadline, Algorithm, DiffOp};

use budget::{
    compare_deadline, compared_chars, document_too_large, line_too_long_to_compare, CompareBudget,
    TOKENIZE_COST_PER_CHAR,
};
pub use intra_line::LineSegment;
use intra_line::{
    diff_line_segments, line_similarity, similar_enough_to_pair, tokenize_line, PairSegments,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    Context,
    Removed,
    Added,
    /// A removed line beside the added line that replaced it.
    Modified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffRow {
    pub kind: RowKind,
    pub left_number: Option<usize>,
    pub right_number: Option<usize>,
    pub left_content: String,
    pub right_content: String,
    /// Set only on a modified row whose words were compared; None keeps the
    /// whole-line tint.
    pub left_segments: Option<Vec<LineSegment>>,
    pub right_segments: Option<Vec<LineSegment>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffHunk {
    pub left_start: usize,
    pub left_count: usize,
    pub right_start: usize,
    pub right_count: usize,
    pub rows: Vec<DiffRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentDiff {
    /// The pair is over the size the view renders (see `document_too_large`);
    /// `hunks` is then empty and the view shows a summary.
    pub too_large: bool,
    /// At least one run of replaced lines was past the compare budget or the
    /// time backstop, so it was not aligned by similarity (see
    /// `lay_out_unaligned_run`); the view says so above the hunks.
    pub alignment_cut_short: bool,
    /// Empty when nothing changed.
    pub hunks: Vec<DiffHunk>,
}

const CONTEXT_LINES: usize = 3;

/// Compares two versions of a document for the side-by-side view.
pub fn diff_documents(original: &str, updated: &str) -> DocumentDiff {
    diff_documents_started_at(original, updated, Instant::now())
}

/// The comparison stops refining `COMPARE_TIME_LIMIT` after `started`.
fn diff_documents_started_at(original: &str, updated: &str, started: Instant) -> DocumentDiff {
    diff_documents_within(original, updated, Some(compare_deadline(started)))
}

fn diff_documents_within(original: &str, updated: &str, deadline: Option<Instant>) -> DocumentDiff {
    if document_too_large(original, updated) {
        return DocumentDiff {
            too_large: true,
            alignment_cut_short: false,
            hunks: Vec::new(),
        };
    }
    let BuiltRows {
        rows,
        alignment_cut_short,
    } = build_diff_rows(original, updated, deadline);
    DocumentDiff {
        too_large: false,
        alignment_cut_short,
        hunks: build_hunks(&rows)
            .into_iter()
            .map(|h| h.into_owned(&rows))
            .collect(),
    }
}

/// A row while the diff is built, borrowing the documents' text.
#[derive(Debug, Clone, PartialEq)]
struct Row<'a> {
    kind: RowKind,
    left_number: Option<usize>,
    right_number: Option<usize>,
    left: &'a str,
    right: &'a str,
    segments: Option<PairSegments>,
}

impl<'a> Row<'a> {
    fn context(i: usize, j: usize, left: &'a str, right: &'a str) -> Self {
        Self {
            kind: RowKind::Context,
            left_number: Some(i + 1),
            right_number: Some(j + 1),
            left,
            right,
            segments: None,
        }
    }

    fn removed(i: usize, left: &'a str) -> Self {
        Self {
            kind: RowKind::Removed,
            left_number: Some(i + 1),
            right_number: None,
            left,
            right: "",
            segments: None,
        }
    }

    fn added(j: usize, right: &'a str) -> Self {
        Self {
            kind: RowKind::Added,
            left_number: None,
            right_number: Some(j + 1),
            left: "",
            right,
            segments: None,
        }
    }

    /// A removed and an added line with the same text, as one unchanged row.
    /// Past its time backstop, the line diff can leave an unchanged line in a
    /// run of replaced ones.
    fn unchanged(removed: &Row<'a>, added: &Row<'a>) -> Self {
        Self {
            kind: RowKind::Context,
            left_number: removed.left_number,
            right_number: added.right_number,
            left: removed.left,
            right: added.right,
            segments: None,
        }
    }

    fn modified(removed: &Row<'a>, added: &Row<'a>, segments: Option<PairSegments>) -> Self {
        Self {
            kind: RowKind::Modified,
            left_number: removed.left_number,
            right_number: added.right_number,
            left: removed.left,
            right: added.right,
            segments,
        }
    }

    fn to_owned_row(&self) -> DiffRow {
        let (left_segments, right_segments) = match &self.segments {
            Some(pair) => (Some(pair.left.clone()), Some(pair.right.clone())),
            None => (None, None),
        };
        DiffRow {
            kind: self.kind,
            left_number: self.left_number,
            right_number: self.right_number,
            left_content: self.left.to_string(),
            right_content: self.right.to_string(),
            left_segments,
            right_segments,
        }
    }
}

/// The line diff: `similar`'s exact Myers, which keeps as many unchanged lines
/// as there are to keep. The size limit bounds its work, with the time
/// backstop under that. `Algorithm::Myers` is not exact: in a large rewrite its
/// heuristics can show an unchanged line as removed and added.
fn build_line_rows<'a>(
    left: &[&'a str],
    right: &[&'a str],
    deadline: Option<Instant>,
) -> Vec<Row<'a>> {
    let mut rows = Vec::with_capacity(left.len().max(right.len()));
    for op in capture_diff_slices_deadline(Algorithm::RawMyers, left, right, deadline) {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for k in 0..len {
                    rows.push(Row::context(
                        old_index + k,
                        new_index + k,
                        left[old_index + k],
                        right[new_index + k],
                    ));
                }
            }
            _ => {
                for i in op.old_range() {
                    rows.push(Row::removed(i, left[i]));
                }
                for j in op.new_range() {
                    rows.push(Row::added(j, right[j]));
                }
            }
        }
    }
    rows
}

/// What aligning a run costs, as an upper bound charged before any line is
/// tokenised: tokenising every line, then for each removed × added pair the
/// characters of both lines plus one table cell.
fn alignment_cost(removed: &[Row], added: &[Row]) -> i64 {
    let chars = |line: &str| {
        if line_too_long_to_compare(line) {
            0
        } else {
            compared_chars(line) as i64
        }
    };
    let removed_chars: i64 = removed.iter().map(|row| chars(row.left)).sum();
    let added_chars: i64 = added.iter().map(|row| chars(row.right)).sum();
    let (r, a) = (removed.len() as i64, added.len() as i64);
    let tokenising = (removed_chars + added_chars) * TOKENIZE_COST_PER_CHAR;
    let comparing = a * removed_chars + r * added_chars + r * a;
    tokenising + comparing
}

/// How a run of replaced lines is laid out when it is not aligned by
/// similarity (past the compare budget or the time backstop), in linear time.
/// With as many added lines as removed ones, the k-th removed line is set
/// against the k-th added line: if the two are the same text they form one
/// unchanged row; else, while `pairs_unaligned_lines_by_similarity`, they
/// share a row with word highlights if they are `similar_enough_to_pair` and
/// otherwise stand alone, removed first. Once it says no, the lines between
/// two unchanged rows come as all removed lines, then all added ones. With
/// different counts nothing says which line replaced which, so the removed
/// lines come first, then the added ones, unpaired.
fn lay_out_unaligned_run<'a>(
    removed: Vec<Row<'a>>,
    added: Vec<Row<'a>>,
    budget: &mut CompareBudget,
) -> Vec<Row<'a>> {
    if removed.len() != added.len() {
        let mut rows = removed;
        rows.extend(added);
        return rows;
    }
    let mut rows = Vec::with_capacity(removed.len() + added.len());
    let mut held_removed: Vec<Row<'a>> = Vec::new();
    let mut held_added: Vec<Row<'a>> = Vec::new();
    for (r, a) in removed.into_iter().zip(added) {
        if r.left == a.right {
            rows.append(&mut held_removed);
            rows.append(&mut held_added);
            rows.push(Row::unchanged(&r, &a));
            continue;
        }
        if !pairs_unaligned_lines_by_similarity(budget) {
            held_removed.push(r);
            held_added.push(a);
            continue;
        }
        let pair = match (tokenize_line(r.left), tokenize_line(a.right)) {
            (Some(x), Some(y)) if similar_enough_to_pair(line_similarity(&x, &y)) => {
                Some(diff_line_segments(&x, &y, budget))
            }
            _ => None,
        };
        match pair {
            Some(segments) => rows.push(Row::modified(&r, &a, segments)),
            None => {
                rows.push(r);
                rows.push(a);
            }
        }
    }
    rows.append(&mut held_removed);
    rows.append(&mut held_added);
    rows
}

/// Whether `lay_out_unaligned_run` still tokenises a line pair to pair it by
/// similarity: only before the time backstop. Past it, the lines are only
/// checked for being equal, because tokenising every line of a document of
/// long lines can take several times the backstop: measured, 999 lines of
/// 1,000 CJK characters a side took about 940 ms in a debug build, and take
/// about 250 ms with this check.
fn pairs_unaligned_lines_by_similarity(budget: &CompareBudget) -> bool {
    !budget.out_of_time()
}

/// One run of replaced lines, laid out.
struct LaidOutRun<'a> {
    rows: Vec<Row<'a>>,
    /// The run was laid out by `lay_out_unaligned_run`.
    cut_short: bool,
}

/// Lays out one run of consecutive removed and added lines. An order-keeping
/// alignment picks the pairs that maximise their total weight
/// (`line_similarity`); only pairs `similar_enough_to_pair` qualify. A pair
/// shares a row and gets word highlights, or is one unchanged row when the two
/// lines are the same text; every other line stands alone on its row, removed lines
/// before added ones, ahead of the next pair.
fn pair_replaced_lines<'a>(
    removed: Vec<Row<'a>>,
    added: Vec<Row<'a>>,
    budget: &mut CompareBudget,
) -> LaidOutRun<'a> {
    if removed.is_empty() || added.is_empty() {
        let mut rows = removed;
        rows.extend(added);
        return LaidOutRun {
            rows,
            cut_short: false,
        };
    }
    let cost = alignment_cost(&removed, &added);
    if cost > budget.align_units_left || budget.out_of_time() {
        return LaidOutRun {
            rows: lay_out_unaligned_run(removed, added, budget),
            cut_short: true,
        };
    }
    budget.align_units_left -= cost;

    let left: Vec<_> = removed.iter().map(|row| tokenize_line(row.left)).collect();
    let right: Vec<_> = added.iter().map(|row| tokenize_line(row.right)).collect();
    let (r, a) = (removed.len(), added.len());
    let width = a + 1;
    // best[i * width + j]: the highest total weight of removed[i..] with added[j..].
    let mut best = vec![0.0f64; (r + 1) * width];
    // score[i * a + j]: the pair's weight, or -1 when it does not qualify.
    let mut score = vec![-1.0f64; r * a];
    for i in (0..r).rev() {
        for j in (0..a).rev() {
            let s = match (&left[i], &right[j]) {
                (Some(x), Some(y)) => Some(line_similarity(x, y)),
                _ => None,
            };
            let s = s
                .filter(|&s| similar_enough_to_pair(s))
                .map_or(-1.0, |s| s.weight);
            score[i * a + j] = s;
            let skip = best[(i + 1) * width + j].max(best[i * width + j + 1]);
            best[i * width + j] = if s < 0.0 {
                skip
            } else {
                skip.max(s + best[(i + 1) * width + j + 1])
            };
        }
    }

    let mut rows = Vec::with_capacity(r + a);
    let mut pending_added: Vec<Row<'a>> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < r && j < a {
        let s = score[i * a + j];
        let here = best[i * width + j];
        if s >= 0.0 && here == s + best[(i + 1) * width + j + 1] {
            rows.append(&mut pending_added);
            rows.push(if removed[i].left == added[j].right {
                Row::unchanged(&removed[i], &added[j])
            } else {
                let segments = match (&left[i], &right[j]) {
                    (Some(x), Some(y)) => diff_line_segments(x, y, budget),
                    _ => None,
                };
                Row::modified(&removed[i], &added[j], segments)
            });
            i += 1;
            j += 1;
        } else if here == best[(i + 1) * width + j] {
            rows.push(removed[i].clone());
            i += 1;
        } else {
            pending_added.push(added[j].clone());
            j += 1;
        }
    }
    rows.extend(removed[i..].iter().cloned());
    rows.extend(pending_added);
    rows.extend(added[j..].iter().cloned());
    LaidOutRun {
        rows,
        cut_short: false,
    }
}

/// Every row of the document, and whether any run was not aligned.
struct BuiltRows<'a> {
    rows: Vec<Row<'a>>,
    alignment_cut_short: bool,
}

fn build_diff_rows<'a>(
    original: &'a str,
    updated: &'a str,
    deadline: Option<Instant>,
) -> BuiltRows<'a> {
    let left: Vec<&str> = original.split('\n').collect();
    let right: Vec<&str> = updated.split('\n').collect();
    let line_rows = build_line_rows(&left, &right, deadline);
    let mut budget = CompareBudget::for_document(deadline);
    let mut built = BuiltRows {
        rows: Vec::with_capacity(line_rows.len()),
        alignment_cut_short: false,
    };
    let mut lay_out = |removed, added, built: &mut BuiltRows<'a>| {
        let run = pair_replaced_lines(removed, added, &mut budget);
        built.rows.extend(run.rows);
        built.alignment_cut_short |= run.cut_short;
    };
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for row in line_rows {
        match row.kind {
            RowKind::Removed => removed.push(row),
            RowKind::Added => added.push(row),
            _ => {
                lay_out(
                    std::mem::take(&mut removed),
                    std::mem::take(&mut added),
                    &mut built,
                );
                built.rows.push(row);
            }
        }
    }
    lay_out(removed, added, &mut built);
    built
}

/// A hunk as a range of rows, before its rows are copied out.
#[derive(Debug, PartialEq)]
struct HunkSpan {
    start: usize,
    end: usize,
}

impl HunkSpan {
    fn into_owned(self, rows: &[Row]) -> DiffHunk {
        let rows = &rows[self.start..=self.end];
        let left: Vec<usize> = rows.iter().filter_map(|row| row.left_number).collect();
        let right: Vec<usize> = rows.iter().filter_map(|row| row.right_number).collect();
        DiffHunk {
            left_start: left.first().copied().unwrap_or(0),
            left_count: left.len(),
            right_start: right.first().copied().unwrap_or(0),
            right_count: right.len(),
            rows: rows.iter().map(Row::to_owned_row).collect(),
        }
    }
}

/// Groups the changed rows, each with up to `CONTEXT_LINES` unchanged rows
/// around it, into hunks; hunks whose context touches merge.
fn build_hunks(rows: &[Row]) -> Vec<HunkSpan> {
    let last = rows.len().saturating_sub(1);
    let mut hunks: Vec<HunkSpan> = Vec::new();
    for (index, _) in rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.kind != RowKind::Context)
    {
        let start = index.saturating_sub(CONTEXT_LINES);
        let end = (index + CONTEXT_LINES).min(last);
        match hunks.last_mut() {
            Some(hunk) if start <= hunk.end + 1 => hunk.end = hunk.end.max(end),
            _ => hunks.push(HunkSpan { start, end }),
        }
    }
    hunks
}

#[cfg(test)]
mod tests;
