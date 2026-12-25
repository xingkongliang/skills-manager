//! Word-level comparison of one removed line with the added line it pairs with.

use std::cmp::Ordering;

use serde::Serialize;
use similar::{capture_diff_slices_deadline, Algorithm, DiffOp, DiffableStr};

use super::budget::{line_too_long_to_compare, CompareBudget, MAX_INTRA_LINE_EDITS};

/// One run of a line's text, marked when it differs from the other side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineSegment {
    pub text: String,
    pub changed: bool,
}

/// The highlights of a paired line, both sides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairSegments {
    pub left: Vec<LineSegment>,
    pub right: Vec<LineSegment>,
}

/// A line split into the units that are compared and highlighted.
#[derive(Debug)]
pub struct LineTokens<'a> {
    pub tokens: Vec<&'a str>,
    /// Per token: whether it is anything other than whitespace.
    is_visible: Vec<bool>,
    /// The tokens other than whitespace, with repeats, sorted, so two lines
    /// are compared in one merge.
    visible: Vec<&'a str>,
    /// Any token is a word: see [`is_word`].
    has_words: bool,
}

/// A word or a number, not punctuation or an emoji.
fn is_word(token: &str) -> bool {
    token.chars().any(char::is_alphanumeric)
}

/// Splits a line at Unicode word boundaries (UAX #29, through `similar`'s
/// `unicode` feature): a word, a run of spaces, and each punctuation mark,
/// emoji sequence or CJK ideograph is a token. Boundaries never fall inside a
/// grapheme cluster, so no highlight splits an emoji, its skin tone or a
/// joined sequence. CJK text has no dictionary here, so it is compared one
/// ideograph at a time. None when the line is too long to compare; such a
/// line is never paired by similarity.
pub fn tokenize_line(line: &str) -> Option<LineTokens<'_>> {
    if line_too_long_to_compare(line) {
        return None;
    }
    let tokens = line.tokenize_unicode_words();
    let is_visible: Vec<bool> = tokens
        .iter()
        .map(|token| token.chars().any(|c| !c.is_whitespace()))
        .collect();
    let mut visible: Vec<&str> = tokens
        .iter()
        .zip(&is_visible)
        .filter_map(|(&token, &shows)| shows.then_some(token))
        .collect();
    visible.sort_unstable();
    let has_words = visible.iter().any(|token| is_word(token));
    Some(LineTokens {
        tokens,
        is_visible,
        visible,
        has_words,
    })
}

/// How alike a removed and an added line are, from 0 to 1, by the tokens other
/// than whitespace (words, punctuation, emoji) they share, counted with
/// repeats. Two lines that both have words but share none score 0: markup such
/// as `- [ ]` or `"": "",` alone does not make them alike. Whitespace-only
/// lines (blank, or a lone `\r` left by CRLF) score 1 against each other and 0
/// against anything else.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity {
    /// Shared tokens over the shorter line's: whether the lines may pair at
    /// all. A re-wrapped fragment, or a line with text added at either end,
    /// stays at 1.
    pub overlap: f64,
    /// The overlap plus the shared tokens' part of both lines together: which
    /// of the lines that may pair is the best match. Overlap alone would
    /// prefer a lone `}` to the same line with one word changed; the part of
    /// both lines alone would leave fragments of a re-wrapped paragraph out.
    pub weight: f64,
}

pub fn line_similarity(a: &LineTokens, b: &LineTokens) -> Similarity {
    let (x, y) = (&a.visible, &b.visible);
    if x.is_empty() || y.is_empty() {
        let both = if x.len() == y.len() { 1.0 } else { 0.0 };
        return Similarity {
            overlap: both,
            weight: 2.0 * both,
        };
    }
    let (mut i, mut j, mut shared) = (0, 0, 0usize);
    let mut shares_a_word = false;
    while i < x.len() && j < y.len() {
        match x[i].cmp(y[j]) {
            Ordering::Less => i += 1,
            Ordering::Greater => j += 1,
            Ordering::Equal => {
                shared += 1;
                shares_a_word = shares_a_word || is_word(x[i]);
                i += 1;
                j += 1;
            }
        }
    }
    if a.has_words && b.has_words && !shares_a_word {
        shared = 0;
    }
    let overlap = shared as f64 / x.len().min(y.len()) as f64;
    Similarity {
        overlap,
        weight: overlap + 2.0 * shared as f64 / (x.len() + y.len()) as f64,
    }
}

/// The overlap a removed and an added line need to share a row.
const MIN_PAIR_OVERLAP: f64 = 0.4;

pub fn similar_enough_to_pair(similarity: Similarity) -> bool {
    similarity.overlap >= MIN_PAIR_OVERLAP
}

/// `similar`'s Myers diff (its bounded variant: a long line can hold thousands
/// of tokens, and the edits are only known afterwards), charged to the document's highlight budget at about
/// (tokens on both sides + 1) × (edits + 1). None, after charging what the
/// allowed edits would have cost, past `MAX_INTRA_LINE_EDITS` edits or past
/// what is left of the budget. Past the time backstop the diff is still made,
/// in linear time: `similar` keeps the common start and end and marks the
/// middle as replaced. That is a valid diff, only a coarser one, and still
/// shows a changed line ending or indentation exactly.
fn budgeted_diff(left: &[&str], right: &[&str], budget: &mut CompareBudget) -> Option<Vec<DiffOp>> {
    let size = (left.len() + right.len() + 1) as i64;
    let allowed_edits = MAX_INTRA_LINE_EDITS.min(budget.highlight_units_left / size - 1);
    if allowed_edits < 0 {
        return None;
    }
    let ops = capture_diff_slices_deadline(Algorithm::Myers, left, right, budget.deadline);
    let edits: usize = ops
        .iter()
        .map(|op| match *op {
            DiffOp::Equal { .. } => 0,
            DiffOp::Delete { old_len, .. } => old_len,
            DiffOp::Insert { new_len, .. } => new_len,
            DiffOp::Replace {
                old_len, new_len, ..
            } => old_len + new_len,
        })
        .sum();
    let edits = edits as i64;
    if edits > allowed_edits {
        budget.highlight_units_left -= size * (allowed_edits + 1);
        return None;
    }
    budget.highlight_units_left -= size * (edits + 1);
    Some(ops)
}

/// Marks the tokens each side does not share, at `left_at` and `right_at` of
/// each line.
fn mark_changes(
    ops: &[DiffOp],
    left_at: &[usize],
    right_at: &[usize],
    changed_a: &mut [bool],
    changed_b: &mut [bool],
) {
    for op in ops {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        for old in op.old_range() {
            changed_a[left_at[old]] = true;
        }
        for new in op.new_range() {
            changed_b[right_at[new]] = true;
        }
    }
}

/// Whitespace between two changed tokens joins their highlight, so a replaced
/// phrase shows as one span. Other whitespace stays plain.
fn spread_over_whitespace(line: &LineTokens, changed: &mut [bool]) {
    let n = line.tokens.len();
    let mut next_changed = vec![false; n];
    let mut after = false;
    for k in (0..n).rev() {
        next_changed[k] = after;
        if line.is_visible[k] {
            after = changed[k];
        }
    }
    let mut before = false;
    for k in 0..n {
        if line.is_visible[k] {
            before = changed[k];
        } else if before && next_changed[k] {
            changed[k] = true;
        }
    }
}

/// How a change that touches only whitespace shows (indentation, a doubled
/// space, a CRLF line ending turned LF): the words matched, so the whole lines
/// are diffed again with whitespace runs as tokens, and the differing runs
/// are highlighted. When words changed too, whitespace differences are not
/// highlighted.
fn diff_whitespace_only(
    a: &LineTokens,
    b: &LineTokens,
    budget: &mut CompareBudget,
    changed_a: &mut [bool],
    changed_b: &mut [bool],
) -> bool {
    let Some(ops) = budgeted_diff(&a.tokens, &b.tokens, budget) else {
        return false;
    };
    let all_a: Vec<usize> = (0..a.tokens.len()).collect();
    let all_b: Vec<usize> = (0..b.tokens.len()).collect();
    mark_changes(&ops, &all_a, &all_b, changed_a, changed_b);
    true
}

fn to_segments(tokens: &[&str], changed: &[bool]) -> Vec<LineSegment> {
    let mut segments: Vec<LineSegment> = Vec::new();
    for (k, &text) in tokens.iter().enumerate() {
        match segments.last_mut() {
            Some(last) if last.changed == changed[k] => last.text.push_str(text),
            _ => segments.push(LineSegment {
                text: text.to_string(),
                changed: changed[k],
            }),
        }
    }
    segments
}

fn visible_indexes(line: &LineTokens) -> Vec<usize> {
    (0..line.tokens.len())
        .filter(|&k| line.is_visible[k])
        .collect()
}

/// Word-diffs a paired line against its partner. Only the tokens other than
/// whitespace are compared, so runs of spaces cannot outvote the words in the
/// match. None, meaning "whole-line tint only", when the diff would pass the
/// document budget or `MAX_INTRA_LINE_EDITS`.
pub fn diff_line_segments(
    a: &LineTokens,
    b: &LineTokens,
    budget: &mut CompareBudget,
) -> Option<PairSegments> {
    let mut changed_a = vec![false; a.tokens.len()];
    let mut changed_b = vec![false; b.tokens.len()];
    let left_at = visible_indexes(a);
    let right_at = visible_indexes(b);
    let left: Vec<&str> = left_at.iter().map(|&k| a.tokens[k]).collect();
    let right: Vec<&str> = right_at.iter().map(|&k| b.tokens[k]).collect();
    let ops = budgeted_diff(&left, &right, budget)?;
    if ops.iter().any(|op| !matches!(op, DiffOp::Equal { .. })) {
        mark_changes(&ops, &left_at, &right_at, &mut changed_a, &mut changed_b);
        spread_over_whitespace(a, &mut changed_a);
        spread_over_whitespace(b, &mut changed_b);
    } else if !diff_whitespace_only(a, b, budget, &mut changed_a, &mut changed_b) {
        return None;
    }
    Some(PairSegments {
        left: to_segments(&a.tokens, &changed_a),
        right: to_segments(&b.tokens, &changed_b),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn roomy() -> CompareBudget {
        CompareBudget::new(0, 1_000_000, None)
    }

    fn highlighting(units: i64, deadline: Option<Instant>) -> CompareBudget {
        CompareBudget::new(0, units, deadline)
    }

    fn tokens(line: &str) -> LineTokens<'_> {
        tokenize_line(line).expect("tokenised")
    }

    fn segments_with(left: &str, right: &str, budget: &mut CompareBudget) -> Option<PairSegments> {
        diff_line_segments(&tokens(left), &tokens(right), budget)
    }

    fn segments(left: &str, right: &str) -> PairSegments {
        match segments_with(left, right, &mut roomy()) {
            Some(result) => result,
            None => panic!("not highlighted: {left:?} / {right:?}"),
        }
    }

    fn changed(segments: &[LineSegment]) -> Vec<&str> {
        segments
            .iter()
            .filter(|s| s.changed)
            .map(|s| s.text.as_str())
            .collect()
    }

    fn joined(segments: &[LineSegment]) -> String {
        segments.iter().map(|s| s.text.as_str()).collect()
    }

    fn words(tag: &str, n: usize) -> String {
        (0..n)
            .map(|k| format!("{tag}{k}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn marks_only_the_word_that_changed_mid_line() {
        let result = segments("the quick brown fox", "the slow brown fox");
        assert_eq!(changed(&result.left), ["quick"]);
        assert_eq!(changed(&result.right), ["slow"]);
    }

    #[test]
    fn keeps_every_character_of_both_lines_in_order() {
        let result = segments("  - old item, kept", "  - new item kept!");
        assert_eq!(joined(&result.left), "  - old item, kept");
        assert_eq!(joined(&result.right), "  - new item kept!");
    }

    #[test]
    fn marks_the_whole_word_when_one_character_inside_it_changes() {
        let result = segments("version: colour 12", "version: color 12");
        assert_eq!(changed(&result.left), ["colour"]);
        assert_eq!(changed(&result.right), ["color"]);
    }

    #[test]
    fn joins_a_replaced_phrase_into_one_highlight() {
        let result = segments(
            "we ran every task a subagent got",
            "we ran the work subagents got",
        );
        assert_eq!(changed(&result.left), ["every task a subagent"]);
        assert_eq!(changed(&result.right), ["the work subagents"]);
        assert_eq!(joined(&result.left), "we ran every task a subagent got");
    }

    #[test]
    fn does_not_let_runs_of_spaces_outvote_words() {
        // Matching the spaces instead of the words would mark the shared words too.
        let result = segments(
            "unneeded tests, guards for edge cases that do not matter, extra integration",
            "declining test asks), and list them as follow-ups: unneeded tests, guards for",
        );
        assert_eq!(
            changed(&result.left),
            ["edge cases that do not matter, extra integration"]
        );
        assert_eq!(
            changed(&result.right),
            ["declining test asks), and list them as follow-ups:"]
        );
    }

    #[test]
    fn marks_a_word_removed_after_the_last_shared_word() {
        let result = segments("p m t", "q m");
        assert_eq!(changed(&result.left), ["p", "t"]);
        assert_eq!(changed(&result.right), ["q"]);
    }

    #[test]
    fn marks_text_appended_to_or_prepended_on_a_short_line() {
        let appended = segments("name: foo", "name: foo # the canonical identifier");
        assert_eq!(changed(&appended.right), ["# the canonical identifier"]);
        let prepended = segments("name: foo", "# the canonical identifier name: foo");
        assert_eq!(changed(&prepended.right), ["# the canonical identifier"]);
    }

    #[test]
    fn marks_a_whitespace_only_change() {
        let result = segments("  indent me", "    indent me");
        assert_eq!(changed(&result.left), ["  "]);
        assert_eq!(changed(&result.right), ["    "]);
        assert_eq!(changed(&segments("a  b", "a b").left), ["  "]);
    }

    #[test]
    fn marks_whitespace_added_to_a_blank_line() {
        assert_eq!(changed(&segments("", "  ").right), ["  "]);
    }

    #[test]
    fn marks_a_carriage_return_that_was_dropped() {
        let result = segments("done\r", "done");
        assert_eq!(changed(&result.left), ["\r"]);
        assert!(changed(&result.right).is_empty());
    }

    #[test]
    fn leaves_whitespace_plain_when_words_changed_too() {
        let result = segments("  old\r", "    new");
        assert_eq!(changed(&result.left), ["old"]);
        assert_eq!(changed(&result.right), ["new"]);
    }

    #[test]
    fn highlights_cjk_text_by_ideograph() {
        let result = segments("价格是十元", "价格是九元");
        assert_eq!(joined(&result.left), "价格是十元");
        assert_eq!(changed(&result.left), ["十"]);
        assert_eq!(changed(&result.right), ["九"]);
    }

    #[test]
    fn never_splits_an_emoji_its_skin_tone_or_a_joined_sequence() {
        let tone = segments("ok 👍🏽 done", "ok 👍🏿 done");
        assert_eq!(changed(&tone.left), ["👍🏽"]);
        assert_eq!(changed(&tone.right), ["👍🏿"]);
        let family = segments("ok 👨‍👩‍👧 done", "ok 👨‍👩‍👦 done");
        assert_eq!(changed(&family.left), ["👨‍👩‍👧"]);
        assert_eq!(changed(&family.right), ["👨‍👩‍👦"]);
        let flag = segments("ok 🇧🇷 done", "ok 🇨🇳 done");
        assert_eq!(changed(&flag.left), ["🇧🇷"]);
        assert_eq!(changed(&flag.right), ["🇨🇳"]);
        let accent = segments("cafe\u{301} ok", "cafe ok");
        assert_eq!(changed(&accent.left), ["cafe\u{301}"]);
    }

    #[test]
    fn highlights_words_changed_by_a_letter_in_other_scripts() {
        let result = segments("привет мир", "привет миру");
        assert_eq!(changed(&result.left), ["мир"]);
        assert_eq!(changed(&result.right), ["миру"]);
    }

    #[test]
    fn falls_back_to_the_line_tint_past_400_changed_tokens() {
        // 200 removed + 200 added words = 400 edits.
        let mut budget = highlighting(10_000_000, None);
        assert!(segments_with(&words("a", 200), &words("b", 200), &mut budget).is_some());
        // 200 removed + 201 added = 401 edits.
        let mut budget = highlighting(10_000_000, None);
        assert!(segments_with(&words("a", 200), &words("b", 201), &mut budget).is_none());
    }

    #[test]
    fn charges_tokens_on_both_sides_times_edits_plus_one() {
        // "a b" vs "a c": 2 + 2 visible tokens + 1 = 5, 2 edits: 15 units.
        let mut exact = highlighting(15, None);
        assert!(segments_with("a b", "a c", &mut exact).is_some());
        assert_eq!(exact.highlight_units_left, 0);
        // 14 units allow at most 1 edit (5 x 2 = 10); the diff needs 2 and gives up.
        let mut short = highlighting(14, None);
        assert!(segments_with("a b", "a c", &mut short).is_none());
        assert_eq!(short.highlight_units_left, 4);
        assert!(segments_with("a b", "a c", &mut highlighting(4, None)).is_none());
    }

    #[test]
    fn charges_the_whitespace_pass_too() {
        // Words: 1 + 1 + 1 = 3, no edits: 3 units. Whitespace: 2 + 2 tokens + 1 = 5, 2 edits: 15.
        let mut exact = highlighting(18, None);
        assert_eq!(
            changed(&segments_with(" a", "  a", &mut exact).unwrap().right),
            ["  "]
        );
        assert_eq!(exact.highlight_units_left, 0);
        assert!(segments_with(" a", "  a", &mut highlighting(17, None)).is_none());
    }

    #[test]
    fn coarsens_the_word_diff_past_the_time_backstop() {
        let past = Some(Instant::now() - Duration::from_millis(1));
        let late = |left, right| match segments_with(left, right, &mut highlighting(1_000, past)) {
            Some(result) => result,
            None => panic!("not highlighted past the deadline: {left:?} / {right:?}"),
        };
        // In time, only the words that changed; past it, everything between
        // the common start and end.
        assert_eq!(changed(&segments("p a q", "r a s").left), ["p", "q"]);
        assert_eq!(changed(&late("p a q", "r a s").left), ["p a q"]);
        // A word, a line ending or indentation alone still shows exactly.
        assert_eq!(
            changed(&late("the quick fox", "the slow fox").right),
            ["slow"]
        );
        assert_eq!(changed(&late("done\r", "done").left), ["\r"]);
        assert_eq!(
            changed(&late("  indent me", "    indent me").right),
            ["    "]
        );
    }

    #[test]
    fn overlap_is_shared_tokens_over_the_shorter_line() {
        let overlap = |a, b| line_similarity(&tokens(a), &tokens(b)).overlap;
        assert_eq!(overlap("a b", "a b c d e f"), 1.0);
        assert_eq!(overlap("a b c d e f", "a b"), 1.0);
        assert_eq!(overlap("a b c d", "a x"), 0.5);
        assert_eq!(overlap("zeta alpha", "alpha zeta"), 1.0);
        // A token missing from either side is stepped over on that side only.
        assert_eq!(overlap("a c", "b c"), 0.5);
        assert_eq!(overlap("b c", "a c"), 0.5);
        assert!((overlap("a a b", "a c d") - 1.0 / 3.0).abs() < 1e-9);
        // Punctuation counts, whitespace does not.
        assert!((overlap("a,  b", "a, c") - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn markup_alone_does_not_make_lines_with_words_alike() {
        let overlap = |a, b| line_similarity(&tokens(a), &tokens(b)).overlap;
        assert_eq!(overlap("- [ ] Run it", "- [ ] Ask them"), 0.0);
        assert_eq!(overlap("## 安装", "## 开发"), 0.0);
        assert_eq!(overlap("- [ ] Run it", "- [ ] Run them"), 0.8);
        // Lines without words are compared by what they have.
        assert_eq!(overlap("});", "}, []);"), 1.0);
        assert_eq!(overlap("```", "```bash"), 1.0);
    }

    #[test]
    fn weight_adds_the_part_of_both_lines_that_is_shared() {
        let weight = |a, b| line_similarity(&tokens(a), &tokens(b)).weight;
        // All of the shorter line, 4 of the 8 tokens.
        assert_eq!(weight("a b", "a b c d e f"), 1.5);
        assert_eq!(weight("a b c d e f", "a b"), 1.5);
        // 3 of the shorter line's 4, 6 of the 8 tokens.
        assert_eq!(weight("a b c d", "a b c x"), 1.5);
        assert_eq!(weight("a b", "b a"), 2.0);
    }

    #[test]
    fn similarity_of_whitespace_only_lines() {
        for (a, b, both) in [("", "\r", 1.0), ("  ", "a", 0.0), ("a", "", 0.0)] {
            let similarity = line_similarity(&tokens(a), &tokens(b));
            assert_eq!(similarity.overlap, both, "{a:?} / {b:?}");
            assert_eq!(similarity.weight, 2.0 * both, "{a:?} / {b:?}");
        }
    }

    #[test]
    fn pairs_from_an_overlap_of_0_4() {
        let with = |overlap| Similarity { overlap, weight: 0.1 };
        assert!(similar_enough_to_pair(with(0.4)));
        assert!(!similar_enough_to_pair(with(0.399)));
    }

    #[test]
    fn splits_words_whitespace_runs_and_punctuation() {
        assert_eq!(
            tokens("foo_bar1  = x;").tokens,
            ["foo_bar1", "  ", "=", " ", "x", ";"]
        );
    }

    #[test]
    fn tokenises_10000_characters_and_not_10001() {
        assert!(tokenize_line(&"x".repeat(10_000)).is_some());
        assert!(tokenize_line(&"x".repeat(10_001)).is_none());
    }
}
