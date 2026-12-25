use std::time::{Duration, Instant};

use super::*;

/// Rows built with no time backstop, so results never depend on the machine.
fn rows(original: &str, updated: &str) -> Vec<DiffRow> {
    build_diff_rows(original, updated, None)
        .rows
        .iter()
        .map(Row::to_owned_row)
        .collect()
}

fn doc(lines: &[&str]) -> String {
    lines.join("\n")
}

type Shape = (RowKind, Option<usize>, Option<usize>, String, String);

fn shape(rows: &[DiffRow]) -> Vec<Shape> {
    rows.iter()
        .map(|r| {
            (
                r.kind,
                r.left_number,
                r.right_number,
                r.left_content.clone(),
                r.right_content.clone(),
            )
        })
        .collect()
}

fn kinds(rows: &[DiffRow]) -> Vec<RowKind> {
    rows.iter().map(|r| r.kind).collect()
}

/// A row as (kind, left number, right number, changed text left, changed text right);
/// the changed text is None on a row without word highlights.
type Highlight = (
    RowKind,
    Option<usize>,
    Option<usize>,
    Option<Vec<String>>,
    Option<Vec<String>>,
);

fn highlights(rows: &[DiffRow]) -> Vec<Highlight> {
    let changed = |segments: &Option<Vec<LineSegment>>| {
        segments.as_ref().map(|s| {
            s.iter()
                .filter(|s| s.changed)
                .map(|s| s.text.clone())
                .collect()
        })
    };
    rows.iter()
        .map(|r| {
            (
                r.kind,
                r.left_number,
                r.right_number,
                changed(&r.left_segments),
                changed(&r.right_segments),
            )
        })
        .collect()
}

fn s(texts: &[&str]) -> Option<Vec<String>> {
    Some(texts.iter().map(|t| t.to_string()).collect())
}

fn context(l: usize, r: usize) -> Highlight {
    (RowKind::Context, Some(l), Some(r), None, None)
}
fn removed(l: usize) -> Highlight {
    (RowKind::Removed, Some(l), None, None, None)
}
fn added(r: usize) -> Highlight {
    (RowKind::Added, None, Some(r), None, None)
}
fn modified(l: usize, r: usize, left: &[&str], right: &[&str]) -> Highlight {
    (RowKind::Modified, Some(l), Some(r), s(left), s(right))
}

fn sh(kind: RowKind, l: Option<usize>, r: Option<usize>, left: &str, right: &str) -> Shape {
    (kind, l, r, left.to_string(), right.to_string())
}

fn removed_rows<'a>(lines: &[&'a str]) -> Vec<Row<'a>> {
    lines
        .iter()
        .enumerate()
        .map(|(k, line)| Row::removed(k, line))
        .collect()
}
fn added_rows<'a>(lines: &[&'a str]) -> Vec<Row<'a>> {
    lines
        .iter()
        .enumerate()
        .map(|(k, line)| Row::added(k, line))
        .collect()
}
fn owned(run: LaidOutRun) -> Vec<DiffRow> {
    run.rows.iter().map(Row::to_owned_row).collect()
}

fn numbered(tag: &str, n: usize) -> String {
    (0..n)
        .map(|k| format!("{tag}{k}"))
        .collect::<Vec<_>>()
        .join("\n")
}

// ── Line diff ──

#[test]
fn leaves_a_pure_insertion_and_a_pure_deletion_unpaired() {
    assert_eq!(
        shape(&rows(&doc(&["a", "b"]), &doc(&["a", "x", "b"]))),
        [
            sh(RowKind::Context, Some(1), Some(1), "a", "a"),
            sh(RowKind::Added, None, Some(2), "", "x"),
            sh(RowKind::Context, Some(2), Some(3), "b", "b"),
        ]
    );
    assert_eq!(
        shape(&rows(&doc(&["a", "x", "b"]), &doc(&["a", "b"]))),
        [
            sh(RowKind::Context, Some(1), Some(1), "a", "a"),
            sh(RowKind::Removed, Some(2), None, "x", ""),
            sh(RowKind::Context, Some(3), Some(2), "b", "b"),
        ]
    );
}

#[test]
fn never_pairs_lines_across_an_unchanged_line() {
    assert_eq!(
        shape(&rows(
            &doc(&["old one", "keep", "keep2"]),
            &doc(&["keep", "new one", "keep2"])
        )),
        [
            sh(RowKind::Removed, Some(1), None, "old one", ""),
            sh(RowKind::Context, Some(2), Some(1), "keep", "keep"),
            sh(RowKind::Added, None, Some(2), "", "new one"),
            sh(RowKind::Context, Some(3), Some(3), "keep2", "keep2"),
        ]
    );
}

#[test]
fn pairs_a_change_at_the_very_end_of_the_document() {
    assert_eq!(
        shape(&rows(&doc(&["a", "old line"]), &doc(&["a", "new line"]))),
        [
            sh(RowKind::Context, Some(1), Some(1), "a", "a"),
            sh(RowKind::Modified, Some(2), Some(2), "old line", "new line"),
        ]
    );
}

#[test]
fn compares_documents_of_any_edit_count_within_the_size_budget() {
    // 2,000 removed + 1 added: inside the size budget, and no cap on edits applies.
    let result = diff_documents_within(&numbered("a", 2_000), &numbered("b", 1), None);
    assert!(!result.too_large);
    let rows: Vec<&DiffRow> = result.hunks.iter().flat_map(|h| &h.rows).collect();
    assert_eq!(rows.len(), 2_001);
}

#[test]
fn reports_too_large_without_rows_past_the_size_budget() {
    // 1,200 x 1,200 lines: 1,442,401 cells.
    let result = diff_documents(&numbered("a", 1_200), &numbered("b", 1_200));
    assert_eq!(
        result,
        DocumentDiff {
            too_large: true,
            alignment_cut_short: false,
            hunks: vec![]
        }
    );
}

#[test]
fn reports_no_hunks_for_identical_documents() {
    assert_eq!(
        diff_documents("same\ntext", "same\ntext"),
        DocumentDiff {
            too_large: false,
            alignment_cut_short: false,
            hunks: vec![]
        }
    );
    assert_eq!(
        diff_documents("", ""),
        DocumentDiff {
            too_large: false,
            alignment_cut_short: false,
            hunks: vec![]
        }
    );
}

#[test]
fn diffs_against_an_empty_document() {
    let result = diff_documents("", "a\nb");
    assert_eq!(
        result
            .hunks
            .iter()
            .map(|h| (h.left_start, h.left_count, h.right_start, h.right_count))
            .collect::<Vec<_>>(),
        [(1, 1, 1, 2)]
    );
    // The empty line pairs with nothing; both new lines stand alone.
    assert_eq!(
        kinds(&result.hunks[0].rows),
        [RowKind::Removed, RowKind::Added, RowKind::Added]
    );
}

// ── Pairing by similarity ──

// The user's screenshot: a paragraph re-wrapped after two sentences were
// added in front of it. Old lines 97-100, new lines 97-102.
const FIXTURE_REMOVED: [&str; 4] = [
    "Decline the rest with a written reason, and list them as follow-ups:",
    "unneeded tests, guards for edge cases that do not matter, extra integration",
    "or compatibility, and small performance costs. Prefer the fix that deletes or",
    "narrows code.",
];
const FIXTURE_ADDED: [&str; 6] = [
    "Prove each fix before pushing, and commit a new test only if it clears the",
    "repo's testing bar (do not add a test by default for every review-round fix).",
    "Decline the rest with a written reason (citing the repo's testing bar when",
    "declining test asks), and list them as follow-ups: unneeded tests, guards for",
    "edge cases that do not matter, extra integration or compatibility, and small",
    "performance costs. Prefer the fix that deletes or narrows code.",
];

#[test]
fn pairs_each_line_of_a_re_wrapped_paragraph_with_the_line_it_moved_to() {
    let before: Vec<String> = (1..=96).map(|k| format!("line {k}")).collect();
    let mut original: Vec<&str> = before.iter().map(String::as_str).collect();
    let mut updated = original.clone();
    original.extend(FIXTURE_REMOVED);
    original.push("end");
    updated.extend(FIXTURE_ADDED);
    updated.push("end");
    let result = rows(&original.join("\n"), &updated.join("\n"));
    assert_eq!(
        highlights(&result)[96..],
        [
            added(97),
            added(98),
            modified(
                97,
                99,
                &[", and list them as follow-ups:"],
                &["(citing the repo's testing bar when"]
            ),
            modified(
                98,
                100,
                &["edge cases that do not matter, extra integration"],
                &["declining test asks), and list them as follow-ups:"],
            ),
            modified(
                99,
                101,
                &["performance costs. Prefer the fix that deletes or"],
                &["edge cases that do not matter, extra integration"],
            ),
            modified(
                100,
                102,
                &[],
                &["performance costs. Prefer the fix that deletes or"]
            ),
            context(101, 103),
        ]
    );
}

const FOO: &str = "- Use the foo tool when the user asks for bar.";
const BAZ: &str = "- Use the baz tool when the user asks for qux.";
const NEVER: &str = "- Never call the network without asking first.";
const FOO_NEW: &str = "- Use the foo tool when the user asks for bar or zed.";
const BAZ_NEW: &str = "- Use the baz tool whenever the user asks for qux.";
const NEVER_NEW: &str = "- Never call the network without asking the user first.";
const OTHER: &str = "- Prefer short answers.";

#[test]
fn leaves_a_line_inserted_at_the_top_of_a_run_alone() {
    assert_eq!(
        highlights(&rows(
            &doc(&["x", FOO, BAZ, NEVER, "y"]),
            &doc(&["x", OTHER, FOO_NEW, BAZ_NEW, NEVER_NEW, "y"])
        )),
        [
            context(1, 1),
            added(2),
            modified(2, 3, &[], &["or zed"]),
            modified(3, 4, &["when"], &["whenever"]),
            modified(4, 5, &[], &["the user"]),
            context(5, 6),
        ]
    );
}

#[test]
fn leaves_a_line_inserted_mid_run_alone() {
    assert_eq!(
        highlights(&rows(
            &doc(&["x", FOO, BAZ, NEVER, "y"]),
            &doc(&["x", FOO_NEW, OTHER, BAZ_NEW, NEVER_NEW, "y"])
        )),
        [
            context(1, 1),
            modified(2, 2, &[], &["or zed"]),
            added(3),
            modified(3, 4, &["when"], &["whenever"]),
            modified(4, 5, &[], &["the user"]),
            context(5, 6),
        ]
    );
}

#[test]
fn leaves_a_line_deleted_from_the_top_of_a_run_alone() {
    assert_eq!(
        highlights(&rows(
            &doc(&["x", FOO, BAZ, NEVER, "y"]),
            &doc(&["x", BAZ_NEW, NEVER_NEW, "y"])
        )),
        [
            context(1, 1),
            removed(2),
            modified(3, 2, &["when"], &["whenever"]),
            modified(4, 3, &[], &["the user"]),
            context(5, 4),
        ]
    );
}

#[test]
fn pairs_yaml_keys_with_their_own_key_after_a_key_is_inserted_above() {
    let result = rows(
        &doc(&[
            "x",
            "timeout_seconds: 30",
            "max_connections: 10",
            "retries: 2",
            "y",
        ]),
        &doc(&[
            "x",
            "log_level: info",
            "timeout_seconds: 60",
            "max_connections: 20",
            "retries: 3",
            "y",
        ]),
    );
    assert_eq!(
        highlights(&result),
        [
            context(1, 1),
            added(2),
            modified(2, 3, &["30"], &["60"]),
            modified(3, 4, &["10"], &["20"]),
            modified(4, 5, &["2"], &["3"]),
            context(5, 6),
        ]
    );
}

#[test]
fn pairs_by_similarity_when_the_counts_are_equal() {
    let result = rows(
        &doc(&["alpha beta gamma", "delta epsilon zeta", "end"]),
        &doc(&["delta epsilon eta", "one two three", "end"]),
    );
    assert_eq!(
        highlights(&result),
        [
            removed(1),
            modified(2, 1, &["zeta"], &["eta"]),
            added(2),
            context(3, 3)
        ]
    );
}

#[test]
fn pairs_the_closer_match_when_replaced_lines_swapped_places() {
    let result = rows(
        &doc(&["red green blue", "cat dog bird", "end"]),
        &doc(&["cat dog fish", "red green blue pink", "end"]),
    );
    assert_eq!(
        highlights(&result),
        [
            added(1),
            modified(1, 2, &[], &["pink"]),
            removed(2),
            context(3, 3)
        ]
    );
}

#[test]
fn pairs_a_line_with_its_closest_match_not_the_first_similar_one() {
    // Half of the removed line's tokens are in new line 1, all of them in new line 2.
    let result = rows(
        &doc(&["alpha beta gamma delta", "end"]),
        &doc(&[
            "alpha beta one two",
            "alpha beta gamma delta epsilon",
            "end",
        ]),
    );
    assert_eq!(
        highlights(&result),
        [added(1), modified(1, 2, &[], &["epsilon"]), context(2, 3)]
    );
}

#[test]
fn pairs_an_edited_line_with_its_edit_not_with_a_short_line_it_contains() {
    // Every token of `}`, the fence and `npm test` is in the removed line.
    for (old, new, short) in [
        ("if ready { start(server); }", "if ready { start(client); }", "}"),
        ("Run `a` and then `b` in the shell", "Run `a` and then `c` in the shell", "```"),
        ("Run `npm test` before pushing.", "Run `npm test` before a push.", "npm test"),
    ] {
        let result = rows(&doc(&[old, "end"]), &doc(&[short, new, "end"]));
        let kinds = kinds(&result);
        assert_eq!(kinds, [RowKind::Added, RowKind::Modified, RowKind::Context], "{short}");
        assert_eq!(result[1].right_content, new);
    }
}

#[test]
fn pairs_an_edited_short_line_with_its_edit_not_with_a_long_line_holding_its_words() {
    let old = "- Run the tests.";
    let new = "- Run the checks.";
    let long = "- Before you run anything, Run the setup, wait until it ends, and only then start the tests.";
    let result = rows(&doc(&[old, "end"]), &doc(&[long, new, "end"]));
    assert_eq!(kinds(&result), [RowKind::Added, RowKind::Modified, RowKind::Context]);
    assert_eq!(result[1].right_content, new);
}

#[test]
fn never_pairs_checklist_items_that_share_only_their_markup() {
    let result = rows(
        &doc(&["- [ ] Run the tests", "- [ ] Update the docs", "end"]),
        &doc(&["- [ ] Ask for a review", "- [ ] Rebase on main", "- [ ] Run all the tests", "end"]),
    );
    assert_eq!(
        highlights(&result),
        [
            added(1),
            added(2),
            modified(1, 3, &[], &["all"]),
            removed(2),
            context(3, 4)
        ]
    );
}

/// How many lines two documents can keep: their longest common subsequence.
fn most_lines_kept(left: &[String], right: &[String]) -> usize {
    let mut best = vec![0; right.len() + 1];
    for l in left {
        let mut diagonal = 0;
        for (j, r) in right.iter().enumerate() {
            let above = best[j + 1];
            best[j + 1] = if l == r { diagonal + 1 } else { above.max(best[j]) };
            diagonal = above;
        }
    }
    best[right.len()]
}

#[test]
fn keeps_every_unchanged_line_in_a_large_rewrite() {
    // 900 lines a side out of 300 texts, in an order fixed by the seed.
    let side = |mut seed: u32| -> Vec<String> {
        (0..900)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                format!("line {}", (seed >> 16) % 300)
            })
            .collect()
    };
    let (left, right) = (side(1), side(2));
    let result = rows(&left.join("\n"), &right.join("\n"));
    let kept = result.iter().filter(|row| row.kind == RowKind::Context).count();
    assert_eq!(kept, most_lines_kept(&left, &right));
}

#[test]
fn shows_an_unchanged_line_left_in_an_aligned_run_as_unchanged() {
    // A line diff cut short by the time backstop can do this.
    let mut budget = CompareBudget::for_document(None);
    let run = pair_replaced_lines(
        removed_rows(&["old one", "keep"]),
        added_rows(&["new uno", "extra", "keep"]),
        &mut budget,
    );
    assert!(!run.cut_short);
    assert_eq!(highlights(&owned(run)), [removed(1), added(1), added(2), context(2, 3)]);
}

#[test]
fn pairs_within_each_run_when_changes_alternate_with_unchanged_lines() {
    let result = rows(
        &doc(&["alpha one", "keep", "gamma three", "keep2"]),
        &doc(&[
            "alpha uno",
            "keep",
            "gamma tres",
            "brand new",
            "keep2",
            "tail",
        ]),
    );
    assert_eq!(
        highlights(&result),
        [
            modified(1, 1, &["one"], &["uno"]),
            context(2, 2),
            modified(3, 3, &["three"], &["tres"]),
            added(4),
            context(4, 5),
            added(6),
        ]
    );
}

#[test]
fn pairs_a_line_with_text_appended_or_prepended() {
    // Measured against the longer line, 3 of 9 tokens are shared; against the
    // shorter one, all 3 are.
    let tail = "# the canonical identifier used everywhere";
    assert_eq!(
        highlights(&rows("name: foo", &format!("name: foo {tail}"))),
        [modified(1, 1, &[], &[tail])]
    );
    assert_eq!(
        highlights(&rows(&format!("name: foo {tail}"), "name: foo")),
        [modified(1, 1, &[tail], &[])]
    );
    assert_eq!(
        highlights(&rows("name: foo", &format!("{tail} name: foo"))),
        [modified(1, 1, &[], &[tail])]
    );
}

#[test]
fn pairs_lines_sharing_40_percent_and_not_19_of_48() {
    // 2 of 5 tokens shared: exactly 40%.
    assert_eq!(
        shape(&rows("a b c d e", "a b x y z")),
        [sh(
            RowKind::Modified,
            Some(1),
            Some(1),
            "a b c d e",
            "a b x y z"
        )]
    );
    // 19 of 48 tokens shared: 39.6%.
    let shared: Vec<String> = (0..19).map(|k| format!("s{k}")).collect();
    let own = |tag: &str| (0..29).map(|k| format!("{tag}{k}")).collect::<Vec<_>>();
    let left = [shared.clone(), own("l")].concat().join(" ");
    let right = [shared, own("r")].concat().join(" ");
    assert_eq!(
        kinds(&rows(&left, &right)),
        [RowKind::Removed, RowKind::Added]
    );
}

#[test]
fn shows_a_crlf_to_lf_change_on_every_line_as_a_highlighted_line_ending() {
    assert_eq!(
        highlights(&rows("a\r\nb c\r\n\r\nd", "a\nb c\n\nd")),
        [
            modified(1, 1, &["\r"], &[]),
            modified(2, 2, &["\r"], &[]),
            modified(3, 3, &["\r"], &[]),
            context(4, 4),
        ]
    );
}

#[test]
fn pairs_a_blank_line_with_one_that_gained_whitespace_but_not_with_text() {
    assert_eq!(
        highlights(&rows(&doc(&["a", "", "b"]), &doc(&["a", "  ", "b"])))[1],
        modified(2, 2, &[], &["  "])
    );
    assert_eq!(
        kinds(&rows(&doc(&["a", "", "b"]), &doc(&["a", "text", "b"]))),
        [
            RowKind::Context,
            RowKind::Removed,
            RowKind::Added,
            RowKind::Context
        ]
    );
}

#[test]
fn never_pairs_a_line_over_10000_characters_on_either_side() {
    let line = |chars: usize| format!("{} end", "x".repeat(chars - 4));
    // "end" is half of "x end": similar enough, so only the length decides.
    assert_eq!(kinds(&rows(&line(10_000), "x end")), [RowKind::Modified]);
    assert_eq!(
        kinds(&rows(&line(10_001), "x end")),
        [RowKind::Removed, RowKind::Added]
    );
    assert_eq!(kinds(&rows("x end", &line(10_000))), [RowKind::Modified]);
    assert_eq!(
        kinds(&rows("x end", &line(10_001))),
        [RowKind::Removed, RowKind::Added]
    );
}

#[test]
fn charges_nothing_to_align_a_line_too_long_to_compare() {
    // 400 lines of 10,001 characters are never tokenised. Counted, they would
    // cost at least 400 x 10,001 x 6 = 24,002,400 units to tokenise, past the
    // budget, and the run would pair by position without highlights.
    let long = "x".repeat(10_001);
    let mut original: Vec<&str> = vec![long.as_str(); 400];
    original.push("the quick fox");
    let result = rows(&original.join("\n"), "the slow fox");
    assert_eq!(
        highlights(&result)[400],
        modified(401, 1, &["quick"], &["slow"])
    );
    assert!(result[..400].iter().all(|r| r.kind == RowKind::Removed));
}

#[test]
fn charges_the_alignment_before_tokenising() {
    // "foo" and "bar": 6 characters x 6 to tokenise, 3 + 3 + 1 to compare: 43 units.
    let mut short = CompareBudget::new(42, 0, None);
    let run = pair_replaced_lines(removed_rows(&["foo"]), added_rows(&["bar"]), &mut short);
    assert!(run.cut_short);
    assert_eq!(short.align_units_left, 42);
    let mut exact = CompareBudget::new(43, 0, None);
    let run = pair_replaced_lines(removed_rows(&["foo"]), added_rows(&["bar"]), &mut exact);
    assert!(!run.cut_short);
    assert_eq!(kinds(&owned(run)), [RowKind::Removed, RowKind::Added]);
    assert_eq!(exact.align_units_left, 0);
}

// ── Runs too big to align ──

/// Rows of a document and whether a run was cut short, with no time backstop.
fn rows_and_note(original: &str, updated: &str) -> (Vec<DiffRow>, bool) {
    let built = build_diff_rows(original, updated, None);
    (
        built.rows.iter().map(Row::to_owned_row).collect(),
        built.alignment_cut_short,
    )
}

fn item(k: usize) -> String {
    format!("- item {k}: use the foo tool when the user asks for bar")
}

/// `n` list items, each with " or zed" appended, below one inserted line.
fn edited_list(n: usize, inserted: &str) -> (String, String) {
    let original: Vec<String> = (0..n).map(item).collect();
    let mut updated = vec![inserted.to_string()];
    updated.extend((0..n).map(|k| format!("{} or zed", item(k))));
    (original.join("\n"), updated.join("\n"))
}

fn each_paired_with_the_next_line(rows: &[DiffRow]) -> bool {
    rows.iter()
        .all(|r| r.kind == RowKind::Modified && r.right_number == r.left_number.map(|l| l + 1))
}

#[test]
fn aligns_200_edited_lines_below_an_inserted_line() {
    let (original, updated) = edited_list(200, OTHER);
    let (result, cut_short) = rows_and_note(&original, &updated);
    assert!(!cut_short);
    assert_eq!(result.len(), 201);
    assert_eq!(highlights(&result)[0], added(1));
    assert!(each_paired_with_the_next_line(&result[1..]));
    assert_eq!(
        highlights(&result)[200],
        modified(200, 201, &[], &["or zed"])
    );
}

#[test]
fn highlights_200_re_indented_lines() {
    let original: Vec<String> = (0..200).map(|k| format!("  {}", item(k))).collect();
    let updated: Vec<String> = (0..200).map(|k| format!("    {}", item(k))).collect();
    let (result, cut_short) = rows_and_note(&original.join("\n"), &updated.join("\n"));
    assert!(!cut_short);
    assert_eq!(result.len(), 200);
    assert!(highlights(&result)
        .iter()
        .enumerate()
        .all(|(k, row)| *row == modified(k + 1, k + 1, &["  "], &["    "])));
}

#[test]
fn highlights_the_line_ending_of_200_lines_turned_from_crlf_to_lf() {
    let original: Vec<String> = (0..200).map(|k| format!("{}\r", item(k))).collect();
    let updated: Vec<String> = (0..200).map(item).collect();
    let (result, cut_short) = rows_and_note(&original.join("\n"), &updated.join("\n"));
    assert!(!cut_short);
    assert_eq!(result.len(), 200);
    assert!(highlights(&result)
        .iter()
        .enumerate()
        .all(|(k, row)| *row == modified(k + 1, k + 1, &["\r"], &[])));
}

#[test]
fn aligns_a_run_that_costs_24_million_units_and_not_one_character_more() {
    // 447 items, the first with 17 characters appended, against a line of 388
    // characters inserted above the 447 items with " or zed" appended:
    // 6 x (24,492 + 28,015) to tokenise, 448 x 24,492 + 447 x 28,015 to
    // compare, plus 447 x 448 cells: 24,000,000 units.
    let first = |pad: usize| format!("{} {}", item(0), "p".repeat(pad));
    let document = |pad: usize| {
        let (original, updated) = edited_list(447, &"n".repeat(388));
        (original.replacen(&item(0), &first(pad), 1), updated)
    };
    let (original, updated) = document(16);
    let (result, cut_short) = rows_and_note(&original, &updated);
    assert!(!cut_short);
    assert_eq!(result.len(), 448);
    assert!(each_paired_with_the_next_line(&result[1..]));
    // The alignment spent its whole budget; word highlights have their own.
    assert_eq!(
        highlights(&result)[447],
        modified(447, 448, &[], &["or zed"])
    );
    // One character more costs 448 + 6 units: past the budget. The counts
    // differ, so nothing says which line replaced which: removed lines first,
    // then added ones, unpaired.
    let (original, updated) = document(17);
    let (result, cut_short) = rows_and_note(&original, &updated);
    assert!(cut_short);
    assert_eq!(
        kinds(&result),
        [vec![RowKind::Removed; 447], vec![RowKind::Added; 448]].concat()
    );
    assert_eq!(result[0].left_number, Some(1));
    assert_eq!(result[447].right_number, Some(1));
}

/// Line `k` of a run past the alignment budget: even lines are edited, odd
/// lines replaced by unrelated text.
fn step(k: usize, new: bool) -> String {
    match (k % 2, new) {
        (0, false) => format!("- step {k}: run the tests before pushing"),
        (0, true) => format!("- step {k}: run the tests before you push"),
        (_, false) => format!("- note {k}: lorem ipsum dolor sit"),
        (_, true) => format!("- zzz {k}: qqq www eee rrr"),
    }
}

/// Rows of a run of steps laid out without alignment, starting at document
/// line `first`: each edited pair highlighted, each unrelated pair unpaired.
fn steps_laid_out_in_place(first: usize, count: usize) -> Vec<Highlight> {
    (0..count)
        .flat_map(|k| {
            let line = first + k;
            if k % 2 == 0 {
                vec![modified(line, line, &["pushing"], &["you push"])]
            } else {
                vec![removed(line), added(line)]
            }
        })
        .collect()
}

#[test]
fn pairs_alike_lines_in_place_past_the_budget_when_the_counts_are_equal() {
    // 500 lines on each side, the edited ones with a tail, of 60 characters
    // on average: 29,739,680 units to align.
    let tail = " to the remote branch before the release is cut";
    let line = |k: usize, new: bool| match k % 2 {
        0 => step(k, new) + tail,
        _ => step(k, new),
    };
    let original: Vec<String> = (0..500).map(|k| line(k, false)).collect();
    let updated: Vec<String> = (0..500).map(|k| line(k, true)).collect();
    let (result, cut_short) = rows_and_note(&original.join("\n"), &updated.join("\n"));
    assert!(cut_short);
    assert_eq!(highlights(&result), steps_laid_out_in_place(1, 500));
}

#[test]
fn lays_out_a_later_run_in_place_once_earlier_runs_spent_the_budget() {
    // Run 1, 400 edited items: 19,071,480 units. Run 2, 300 steps: 6,448,680
    // units, which fit alone but not in the 4,928,520 left after run 1.
    let steps = |new: bool| (0..300).map(|k| step(k, new)).collect::<Vec<_>>();
    let (items_old, items_new) = edited_list(400, "");
    let items_new = items_new.strip_prefix('\n').unwrap_or_default().to_string();
    let original = [items_old, "keep".into(), steps(false).join("\n")].join("\n");
    let updated = [items_new, "keep".into(), steps(true).join("\n")].join("\n");
    let (result, cut_short) = rows_and_note(&original, &updated);
    assert!(cut_short);
    assert!(result[..400]
        .iter()
        .all(|r| r.kind == RowKind::Modified && r.left_number == r.right_number));
    assert_eq!(highlights(&result)[400], context(401, 401));
    let laid_out: Vec<Highlight> = steps_laid_out_in_place(402, 300);
    assert_eq!(highlights(&result)[401..], laid_out[..]);
    // Alone, run 2 is aligned.
    let (_, cut_short) = rows_and_note(&steps(false).join("\n"), &steps(true).join("\n"));
    assert!(!cut_short);
}

/// Line `k` of 200 words, every other word changed when `new`.
fn long_line(k: usize, new: bool) -> String {
    (0..200)
        .map(|i| match (i % 2, new) {
            (1, true) => format!("l{k}x{i}"),
            _ => format!("l{k}w{i}"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn keeps_the_row_tint_but_not_the_highlights_once_the_highlight_pool_is_spent() {
    // 60 pairs of 200 words a side (the word diff skips whitespace), 100
    // replaced in each: 200 edits, so each word diff costs (200 + 200 + 1) x
    // 201 = 80,601 units. 49 of them fit in the 4,000,000 units; the 50th
    // would need 200 edits with 125 allowed.
    let original: Vec<String> = (0..60).map(|k| long_line(k, false)).collect();
    let updated: Vec<String> = (0..60).map(|k| long_line(k, true)).collect();
    let (result, cut_short) = rows_and_note(&original.join("\n"), &updated.join("\n"));
    assert!(!cut_short);
    assert_eq!(result.len(), 60);
    assert!(result
        .iter()
        .all(|r| r.kind == RowKind::Modified && r.left_number == r.right_number));
    let highlighted = result.iter().filter(|r| r.left_segments.is_some()).count();
    assert_eq!(highlighted, 49);
    assert!(result[..49].iter().all(|r| r.right_segments.is_some()));
    assert_eq!(
        highlights(&result)[49],
        (RowKind::Modified, Some(50), Some(50), None, None)
    );
}

#[test]
fn lays_out_runs_without_alignment_past_the_time_backstop() {
    let past = Some(Instant::now() - Duration::from_millis(1));
    // Equal counts: no line is tokenised to pair it by similarity, so even the
    // alike pair is not paired: removed lines first, then added ones.
    let mut budget = CompareBudget::new(1_000_000, 1_000_000, past);
    let run = pair_replaced_lines(
        removed_rows(&["the quick fox", "alpha beta"]),
        added_rows(&["the slow fox", "one two"]),
        &mut budget,
    );
    assert!(run.cut_short);
    assert_eq!(
        highlights(&owned(run)),
        [removed(1), removed(2), added(1), added(2)]
    );
    // Different counts: removed lines first, then added ones.
    let mut budget = CompareBudget::new(1_000_000, 1_000_000, past);
    let run = pair_replaced_lines(
        removed_rows(&["the quick fox", "alpha beta"]),
        added_rows(&["the slow fox", "one two", "three"]),
        &mut budget,
    );
    assert!(run.cut_short);
    assert_eq!(
        kinds(&owned(run)),
        [
            RowKind::Removed,
            RowKind::Removed,
            RowKind::Added,
            RowKind::Added,
            RowKind::Added
        ]
    );
    // The whole document still comes back, every line accounted for, and says so.
    let result = diff_documents_within("a\nthe quick fox\nb", "a\nthe slow fox\nb", past);
    assert!(result.alignment_cut_short);
    assert_eq!(
        kinds(&result.hunks[0].rows),
        [
            RowKind::Context,
            RowKind::Removed,
            RowKind::Added,
            RowKind::Context
        ]
    );
}

#[test]
fn keeps_an_unchanged_line_unchanged_in_a_run_laid_out_past_the_budget() {
    // The added lines are lines 11 and 12 of the new document.
    let mut budget = CompareBudget::new(0, 1_000_000, None);
    let run = pair_replaced_lines(
        removed_rows(&["the quick fox", "keep"]),
        vec![Row::added(10, "the slow fox"), Row::added(11, "keep")],
        &mut budget,
    );
    assert!(run.cut_short);
    assert_eq!(
        highlights(&owned(run)),
        [modified(1, 11, &["quick"], &["slow"]), context(2, 12)]
    );
}

#[test]
fn says_nothing_was_cut_short_when_every_run_was_aligned() {
    let result = diff_documents_within("a\nthe quick fox\nb", "a\nthe slow fox\nb", None);
    assert!(!result.alignment_cut_short);
    // A pure insertion or deletion has nothing to align.
    let past = Some(Instant::now() - Duration::from_millis(1));
    assert!(!diff_documents_within("a\nb", "a\nx\nb", past).alignment_cut_short);
}

/// Unchanged "keep" between two changed lines: a fine line diff keeps it as
/// context, a coarse one (past the deadline) replaces the whole middle.
const AROUND_KEEP: (&str, &str) = (
    "top\nold one\nkeep\nold two\nend",
    "top\nnew uno\nkeep\nnew dos\nend",
);

/// The rows of `AROUND_KEEP`, whether "keep" was found by the line diff or
/// set against itself in a coarse run.
fn around_keep_rows() -> Vec<Highlight> {
    vec![
        context(1, 1),
        removed(2),
        added(2),
        context(3, 3),
        removed(4),
        added(4),
        context(5, 5),
    ]
}

#[test]
fn shows_an_unchanged_line_in_a_coarse_run_as_unchanged() {
    let (original, updated) = AROUND_KEEP;
    let past = Some(Instant::now() - Duration::from_millis(1));
    let coarse = diff_documents_within(original, updated, past);
    assert!(coarse.alignment_cut_short);
    assert_eq!(highlights(&coarse.hunks[0].rows), around_keep_rows());
}

#[test]
fn passes_the_deadline_to_the_line_diff() {
    // "keep" sits between runs of different lengths, so only a fine line
    // diff can tell it was unchanged.
    let original = "top\nold one\nkeep\nend";
    let updated = "top\nnew uno\nkeep\nnew dos\nend";
    let fine = diff_documents_within(original, updated, None);
    assert_eq!(
        highlights(&fine.hunks[0].rows),
        [
            context(1, 1),
            removed(2),
            added(2),
            context(3, 3),
            added(4),
            context(4, 5)
        ]
    );
    let past = Some(Instant::now() - Duration::from_millis(1));
    let coarse = diff_documents_within(original, updated, past);
    assert_eq!(
        highlights(&coarse.hunks[0].rows),
        [
            context(1, 1),
            removed(2),
            removed(3),
            added(2),
            added(3),
            added(4),
            context(4, 5)
        ]
    );
}

#[test]
fn stops_refining_250_ms_after_the_comparison_started() {
    let start = Instant::now();
    assert_eq!(compare_deadline(start) - start, Duration::from_millis(250));
    let (original, updated) = AROUND_KEEP;
    // Started later than now, so a slow test run is still in time.
    let later = Instant::now() + Duration::from_secs(3600);
    let in_time = diff_documents_started_at(original, updated, later);
    assert_eq!(in_time, diff_documents_within(original, updated, None));
    let started = Instant::now() - Duration::from_millis(251);
    let late = diff_documents_started_at(original, updated, started);
    assert!(late.alignment_cut_short);
    assert_eq!(highlights(&late.hunks[0].rows), around_keep_rows());
}

// ── Hunks and the wire format ──

#[test]
fn counts_paired_rows_on_both_sides_of_the_hunk_header() {
    let original = doc(&[
        "1", "2", "3", "4", "old 5", "old 6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
        "16", "old 17", "18",
    ]);
    let updated = doc(&[
        "1", "2", "3", "4", "new 5", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
        "new 17", "new 17b", "18",
    ]);
    let result = diff_documents_within(&original, &updated, None);
    assert_eq!(
        result
            .hunks
            .iter()
            .map(|h| (h.left_start, h.left_count, h.right_start, h.right_count))
            .collect::<Vec<_>>(),
        [(2, 8, 2, 7), (14, 5, 13, 6)]
    );
}

#[test]
fn merges_hunks_whose_context_touches_and_keeps_three_lines_around() {
    let numbers = |n: usize| (1..=n).map(|k| k.to_string()).collect::<Vec<_>>();
    let original = numbers(20);
    // Lines 5 and 12 changed: 6 unchanged lines between them, so their 3-line contexts touch.
    let mut updated = original.clone();
    updated[4] = "5 five".into();
    updated[11] = "12 twelve".into();
    let result = diff_documents_within(&original.join("\n"), &updated.join("\n"), None);
    assert_eq!(
        result
            .hunks
            .iter()
            .map(|h| (h.left_start, h.left_count))
            .collect::<Vec<_>>(),
        [(2, 14)]
    );
    // Line 13 instead: 7 unchanged lines between, so two hunks.
    let mut updated = original.clone();
    updated[4] = "5 five".into();
    updated[12] = "13 thirteen".into();
    let result = diff_documents_within(&original.join("\n"), &updated.join("\n"), None);
    assert_eq!(
        result
            .hunks
            .iter()
            .map(|h| (h.left_start, h.left_count))
            .collect::<Vec<_>>(),
        [(2, 7), (10, 7)]
    );
}

#[test]
fn serialises_the_shape_the_view_reads() {
    let json = serde_json::to_value(diff_documents_within(
        "a\nold line\nb",
        "a\nnew line\nb",
        None,
    ))
    .unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "too_large": false,
            "alignment_cut_short": false,
            "hunks": [{
                "left_start": 1, "left_count": 3, "right_start": 1, "right_count": 3,
                "rows": [
                    { "kind": "context", "left_number": 1, "right_number": 1, "left_content": "a", "right_content": "a",
                      "left_segments": null, "right_segments": null },
                    { "kind": "modified", "left_number": 2, "right_number": 2, "left_content": "old line",
                      "right_content": "new line",
                      "left_segments": [{ "text": "old", "changed": true }, { "text": " line", "changed": false }],
                      "right_segments": [{ "text": "new", "changed": true }, { "text": " line", "changed": false }] },
                    { "kind": "context", "left_number": 3, "right_number": 3, "left_content": "b", "right_content": "b",
                      "left_segments": null, "right_segments": null },
                ]
            }]
        })
    );
}
