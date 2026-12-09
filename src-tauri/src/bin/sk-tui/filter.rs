//! What the Skills pane lists: a search over names and descriptions, and a
//! choice of tags, both at once. Pure logic, with the semantics of the desktop
//! app's filter bar (`MySkills.tsx` with `TagFilterPills`): several tags
//! match a skill carrying *any* of them, and "untagged" is one more choice
//! alongside the tags — not an "and" with them.

use std::collections::BTreeSet;

use crate::i18n::{tr, Lang};
use crate::model::{SkillRow, Snapshot};

/// One entry of the tag filter: a tag, or the skills that carry no tag at
/// all. The desktop app spells the latter `UNTAGGED_FILTER`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TagChoice {
    Tag(String),
    Untagged,
}

impl TagChoice {
    pub fn label(&self, lang: Lang) -> String {
        match self {
            TagChoice::Tag(tag) => tag.clone(),
            TagChoice::Untagged => tr(lang, crate::i18n::Key::Untagged).to_string(),
        }
    }
}

/// The search and the tag filter, as the user left them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Substring, case-insensitive, over the name and the description.
    pub query: String,
    /// Empty means every skill; otherwise a skill has to carry one of them
    /// (or no tag at all, when [`TagChoice::Untagged`] is chosen).
    pub tags: BTreeSet<TagChoice>,
}

impl Filter {
    /// Whether anything is filtered out at all.
    pub fn is_active(&self) -> bool {
        !self.query.trim().is_empty() || !self.tags.is_empty()
    }

    /// Whether the pane lists `skill`.
    pub fn matches(&self, skill: &SkillRow) -> bool {
        self.matches_query(skill) && self.matches_tags(skill)
    }

    /// The search alone: name and description, substring, ignoring case.
    pub fn matches_query(&self, skill: &SkillRow) -> bool {
        matches_query(&self.query, skill)
    }

    /// The tags alone, the desktop app's rule.
    pub fn matches_tags(&self, skill: &SkillRow) -> bool {
        matches_tags(&self.tags, skill)
    }

    /// Forget the tags the snapshot no longer offers, as the desktop app
    /// does: a filter whose last skill is gone would otherwise hide every
    /// remaining skill with nothing on screen to say why.
    pub fn prune(&mut self, snapshot: &Snapshot) {
        let offered: BTreeSet<TagChoice> = tag_choices(snapshot).into_iter().collect();
        self.tags.retain(|choice| offered.contains(choice));
    }

    /// The chosen tags as the pane's title spells them, or `None`.
    pub fn tags_label(&self, lang: Lang) -> Option<String> {
        (!self.tags.is_empty()).then(|| {
            self.tags
                .iter()
                .map(|choice| choice.label(lang))
                .collect::<Vec<_>>()
                .join(", ")
        })
    }
}

/// Substring match, ignoring case, over the name and the description. An
/// empty (or blank) query matches everything.
pub fn matches_query(query: &str, skill: &SkillRow) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    skill.name.to_lowercase().contains(&needle)
        || skill
            .description
            .as_deref()
            .is_some_and(|description| description.to_lowercase().contains(&needle))
}

/// The desktop app's rule: with tags chosen, a skill passes when it carries
/// any of them, or carries none at all while "untagged" is one of the chosen.
/// No chosen tag passes everything.
pub fn matches_tags(tags: &BTreeSet<TagChoice>, skill: &SkillRow) -> bool {
    if tags.is_empty() {
        return true;
    }
    let untagged = tags.contains(&TagChoice::Untagged) && skill.tags.is_empty();
    let tagged = skill
        .tags
        .iter()
        .any(|tag| tags.contains(&TagChoice::Tag(tag.clone())));
    untagged || tagged
}

/// Every tag a library skill carries, in the store's order (sorted), and
/// after them "untagged" — but only when some library skill has no tag, as
/// the desktop app only shows that pill then: over a fully tagged list it
/// would filter to nothing.
pub fn tag_choices(snapshot: &Snapshot) -> Vec<TagChoice> {
    let tags: BTreeSet<String> = snapshot
        .skills
        .iter()
        .flat_map(|skill| skill.tags.iter().cloned())
        .collect();
    let mut choices: Vec<TagChoice> = tags.into_iter().map(TagChoice::Tag).collect();
    if snapshot.skills.iter().any(|skill| skill.tags.is_empty()) {
        choices.push(TagChoice::Untagged);
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake;
    use std::path::PathBuf;

    fn skill(id: &str, description: Option<&str>, tags: &[&str]) -> SkillRow {
        SkillRow {
            id: id.to_string(),
            name: id.to_string(),
            description: description.map(str::to_string),
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            source_type: "local".to_string(),
            source_ref: None,
            central_path: PathBuf::from(format!("/library/{id}")),
            cells: Default::default(),
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            skills: vec![
                skill("pdf-tools", Some("Work with PDF files"), &["rust", "cli"]),
                skill("code-review", Some("Review a diff"), &["rust"]),
                skill("PDF-export", Some("Export documents"), &[]),
                skill("untagged", None, &[]),
            ],
            ..fake::snapshot()
        }
    }

    fn names(snapshot: &Snapshot, filter: &Filter) -> Vec<String> {
        snapshot
            .skills
            .iter()
            .filter(|skill| filter.matches(skill))
            .map(|skill| skill.name.clone())
            .collect()
    }

    fn tag(name: &str) -> TagChoice {
        TagChoice::Tag(name.to_string())
    }

    #[test]
    fn the_search_matches_names_and_descriptions_ignoring_case() {
        let snapshot = snapshot();

        assert_eq!(
            names(
                &snapshot,
                &Filter {
                    query: "pdf".into(),
                    tags: BTreeSet::new()
                }
            ),
            ["pdf-tools", "PDF-export"]
        );
        assert_eq!(
            names(
                &snapshot,
                &Filter {
                    query: "DIFF".into(),
                    tags: BTreeSet::new()
                }
            ),
            ["code-review"],
            "the description is searched too"
        );
        assert!(matches_query("", &snapshot.skills[0]));
        assert!(matches_query("   ", &snapshot.skills[0]));
        assert!(!matches_query("pdf", &snapshot.skills[1]));
    }

    #[test]
    fn several_tags_match_any_of_them_as_on_the_desktop_app() {
        let snapshot = snapshot();

        assert_eq!(
            names(
                &snapshot,
                &Filter {
                    query: String::new(),
                    tags: BTreeSet::from([tag("cli")])
                }
            ),
            ["pdf-tools"]
        );
        assert_eq!(
            names(
                &snapshot,
                &Filter {
                    query: String::new(),
                    tags: BTreeSet::from([tag("cli"), tag("rust")])
                }
            ),
            ["pdf-tools", "code-review"],
            "any of the chosen tags, not all of them"
        );
    }

    #[test]
    fn untagged_is_one_more_choice_beside_the_tags() {
        let snapshot = snapshot();

        assert_eq!(
            names(
                &snapshot,
                &Filter {
                    query: String::new(),
                    tags: BTreeSet::from([TagChoice::Untagged])
                }
            ),
            ["PDF-export", "untagged"]
        );
        assert_eq!(
            names(
                &snapshot,
                &Filter {
                    query: String::new(),
                    tags: BTreeSet::from([TagChoice::Untagged, tag("rust")])
                }
            ),
            ["pdf-tools", "code-review", "PDF-export", "untagged"],
            "untagged or tagged: the same \"any\" rule"
        );
    }

    /// The search and the tag filter narrow together.
    #[test]
    fn the_search_and_the_tags_apply_both_at_once() {
        let snapshot = snapshot();
        let filter = Filter {
            query: "pdf".into(),
            tags: BTreeSet::from([tag("cli")]),
        };

        assert_eq!(names(&snapshot, &filter), ["pdf-tools"]);

        let filter = Filter {
            query: "pdf".into(),
            tags: BTreeSet::from([tag("rust")]),
        };
        assert_eq!(
            names(&snapshot, &filter),
            ["pdf-tools"],
            "PDF-export has no tag, so the tag filter drops it"
        );
        assert!(names(
            &snapshot,
            &Filter {
                query: "review".into(),
                tags: BTreeSet::from([tag("cli")]),
            }
        )
        .is_empty());
    }

    #[test]
    fn an_empty_filter_is_not_active_and_lists_everything() {
        let filter = Filter::default();

        assert!(!filter.is_active());
        assert_eq!(names(&snapshot(), &filter).len(), 4);
        assert!(Filter {
            query: " ".into(),
            tags: BTreeSet::new()
        }
        .is_active()
        .then_some(())
        .is_none());
        assert!(Filter {
            query: String::new(),
            tags: BTreeSet::from([TagChoice::Untagged])
        }
        .is_active());
    }

    #[test]
    fn the_choices_list_every_tag_sorted_and_untagged_only_when_it_has_what_to_filter() {
        let choices = tag_choices(&snapshot());

        assert_eq!(choices, vec![tag("cli"), tag("rust"), TagChoice::Untagged]);
        let mut all_tagged = snapshot();
        all_tagged.skills[2].tags = vec!["docs".to_string()];
        all_tagged.skills[3].tags = vec!["misc".to_string()];
        assert_eq!(
            tag_choices(&all_tagged),
            vec![tag("cli"), tag("docs"), tag("misc"), tag("rust")],
            "no untagged entry over a fully tagged library"
        );
        assert!(tag_choices(&Snapshot::default()).is_empty());
    }

    #[test]
    fn prune_drops_the_tags_the_snapshot_no_longer_offers() {
        let mut filter = Filter {
            query: String::new(),
            tags: BTreeSet::from([tag("rust"), tag("gone"), TagChoice::Untagged]),
        };

        filter.prune(&snapshot());

        assert_eq!(
            filter.tags,
            BTreeSet::from([tag("rust"), TagChoice::Untagged])
        );

        let mut all_tagged = snapshot();
        all_tagged.skills[2].tags = vec!["docs".to_string()];
        all_tagged.skills[3].tags = vec!["misc".to_string()];
        filter.prune(&all_tagged);

        assert_eq!(filter.tags, BTreeSet::from([tag("rust")]), "untagged went");
        assert!(filter.is_active(), "rust is still offered");

        let mut no_rust = all_tagged;
        no_rust.skills[0].tags = vec!["cli".to_string()];
        no_rust.skills[1].tags = Vec::new();
        filter.prune(&no_rust);
        assert_eq!(filter.tags, BTreeSet::new());
        assert!(!filter.is_active());
    }

    #[test]
    fn the_tags_label_names_the_choices_in_the_interface_language() {
        let filter = Filter {
            query: String::new(),
            tags: BTreeSet::from([tag("rust"), TagChoice::Untagged]),
        };

        assert_eq!(filter.tags_label(Lang::Zh).as_deref(), Some("rust, 无标签"));
        assert_eq!(
            filter.tags_label(Lang::En).as_deref(),
            Some("rust, untagged")
        );
        assert_eq!(Filter::default().tags_label(Lang::Zh), None);
    }
}
