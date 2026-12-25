//! How much work one document diff may do.

use std::time::{Duration, Instant};

/// The side-by-side view renders every changed row, so a document pair is
/// only compared within these bounds (#658); a larger pair gets a one-line
/// summary instead. These must match `diffExceedsBudget` in
/// `src/lib/diffBudget.ts`: the viewer checks there first so a pair too large
/// never crosses IPC, and the source diff list uses it to decide whether to
/// open every file. This check stays as the guard. The tests on both sides
/// pin the same numbers; change both together.
const MAX_DIFF_CELLS: usize = 1_000_000;
const MAX_DIFF_LINES: usize = 4_000;

/// Lines as the view counts them: one more than the `\n`s, so an empty
/// document is one empty line.
fn line_count(text: &str) -> usize {
    text.bytes().filter(|&b| b == b'\n').count() + 1
}

pub fn document_too_large(original: &str, updated: &str) -> bool {
    let left = line_count(original);
    let right = line_count(updated);
    (left + 1).saturating_mul(right + 1) > MAX_DIFF_CELLS || left + right > MAX_DIFF_LINES
}

/// Aligning the replaced lines of one run is quadratic: every removed line is
/// compared with every added line. All runs of a document share this many
/// work units for it, priced by `alignment_cost`: about one unit per character
/// compared. A run that does not fit, or that starts past the time backstop,
/// is laid out without alignment (`lay_out_unaligned_run`) and the result says
/// so. About 400 removed and 400 added lines of 60 characters fit (20 million
/// units); measured, they align in 45 to 80 ms in a debug build and 7 to 35 ms
/// in release, the less alike the slower. The slowest text per unit is text whose lines share few tokens,
/// such as a block of Chinese rewritten line by line: there 24 million units
/// take about 180 ms in release and about 400 ms in a debug build. So a debug
/// build, or a slow machine, can pass `COMPARE_TIME_LIMIT` inside one such
/// run; the run still
/// finishes aligned, and every later run is laid out without alignment, with
/// the note.
pub const MAX_DOCUMENT_ALIGN_WORK: i64 = 24_000_000;

/// The word highlights of all pairs in a document share this many work units,
/// of about one step of the word diff each. Past it, a pair keeps only its
/// line tint.
pub const MAX_DOCUMENT_HIGHLIGHT_WORK: i64 = 4_000_000;

/// Splitting a line into words is charged six word-diff steps per character.
pub const TOKENIZE_COST_PER_CHAR: i64 = 6;

/// A line longer than this is never tokenised, so it is never paired by
/// similarity and never word-highlighted.
const MAX_COMPARED_LINE_CHARS: usize = 10_000;

/// The word diff of one pair gives up past this many changed tokens; the pair
/// keeps only its line tint.
pub const MAX_INTRA_LINE_EDITS: i64 = 400;

/// A backstop under the work units: after this long, the comparison does only
/// linear work. The line diff and each word diff return a coarser but
/// complete result (`similar` keeps the common start and end and replaces the
/// middle), and no further run is aligned by similarity. The units stop
/// ordinary text well before it.
pub const COMPARE_TIME_LIMIT: Duration = Duration::from_millis(250);

/// When the comparison of a document that started at `started` stops refining.
pub fn compare_deadline(started: Instant) -> Instant {
    started + COMPARE_TIME_LIMIT
}

/// Characters (Unicode scalar values), counting at most one past the cap.
pub fn compared_chars(line: &str) -> usize {
    if line.len() <= MAX_COMPARED_LINE_CHARS {
        return line.chars().count();
    }
    line.chars().take(MAX_COMPARED_LINE_CHARS + 1).count()
}

pub fn line_too_long_to_compare(line: &str) -> bool {
    compared_chars(line) > MAX_COMPARED_LINE_CHARS
}

/// Shared by every line of one document so the total comparison work stays
/// bounded.
#[derive(Debug)]
pub struct CompareBudget {
    pub align_units_left: i64,
    pub highlight_units_left: i64,
    pub deadline: Option<Instant>,
}

impl CompareBudget {
    pub fn new(align_units: i64, highlight_units: i64, deadline: Option<Instant>) -> Self {
        Self {
            align_units_left: align_units,
            highlight_units_left: highlight_units,
            deadline,
        }
    }

    /// The budget of one document.
    pub fn for_document(deadline: Option<Instant>) -> Self {
        Self::new(
            MAX_DOCUMENT_ALIGN_WORK,
            MAX_DOCUMENT_HIGHLIGHT_WORK,
            deadline,
        )
    }

    /// Whether the time backstop has passed; then nothing more is refined.
    pub fn out_of_time(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() > deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> String {
        vec!["x"; n].join("\n")
    }

    #[test]
    fn too_large_past_4000_lines_in_total() {
        // 3,999 + 1 lines: 4,000 lines, 8,000 cells.
        assert!(!document_too_large(&lines(3_999), &lines(1)));
        // 4,000 + 1 lines: 4,001.
        assert!(document_too_large(&lines(4_000), &lines(1)));
    }

    #[test]
    fn too_large_past_a_million_cells() {
        // (999 + 1) x (999 + 1) = 1,000,000 cells.
        assert!(!document_too_large(&lines(999), &lines(999)));
        // (1,000 + 1) x (999 + 1) = 1,001,000.
        assert!(document_too_large(&lines(1_000), &lines(999)));
    }

    #[test]
    fn counts_an_empty_document_as_one_line() {
        assert_eq!(line_count(""), 1);
        assert_eq!(line_count("a\n"), 2);
    }

    #[test]
    fn counts_characters_not_bytes_for_the_line_cap() {
        // 10,000 two-byte characters: 20,000 bytes, still within the cap.
        assert!(!line_too_long_to_compare(&"é".repeat(10_000)));
        assert!(line_too_long_to_compare(&"é".repeat(10_001)));
        assert!(!line_too_long_to_compare(&"x".repeat(10_000)));
        assert!(line_too_long_to_compare(&"x".repeat(10_001)));
    }

    #[test]
    fn out_of_time_only_after_the_deadline() {
        let past = Instant::now() - Duration::from_millis(1);
        assert!(CompareBudget::new(1, 1, Some(past)).out_of_time());
        assert!(!CompareBudget::new(1, 1, None).out_of_time());
        let future = Instant::now() + Duration::from_secs(60);
        assert!(!CompareBudget::new(1, 1, Some(future)).out_of_time());
    }
}
