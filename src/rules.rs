//! The rules `--skip` can turn off: every lint of [`Lint`] and every other
//! rule on the rules site ([`Rule`]), named by their ids there.

use crate::lint::Lint;

/// A rule that isn't one of the script and localisation lints of [`Lint`]:
/// the other lints and the formatting rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    BlankLineSeparators,
    BlankLines,
    ByteOrderMark,
    DescriptorDuplicateKey,
    DescriptorSupportedVersion,
    DuplicateReplacePath,
    FieldOrder,
    FinalNewline,
    Indent,
    JoinShortBlocks,
    LineEndings,
    LocLayout,
    MissingLocalisation,
    NormaliseSpacing,
    RedundantFields,
    ReflowComments,
    ReplacePathMismatch,
    SortEvents,
    SortFocuses,
    SplitDefinitions,
    TrailingWhitespace,
}

impl Rule {
    /// Every rule.
    pub const ALL: [Self; 21] = [
        Self::BlankLineSeparators,
        Self::BlankLines,
        Self::ByteOrderMark,
        Self::DescriptorDuplicateKey,
        Self::DescriptorSupportedVersion,
        Self::DuplicateReplacePath,
        Self::FieldOrder,
        Self::FinalNewline,
        Self::Indent,
        Self::JoinShortBlocks,
        Self::LineEndings,
        Self::LocLayout,
        Self::MissingLocalisation,
        Self::NormaliseSpacing,
        Self::RedundantFields,
        Self::ReflowComments,
        Self::ReplacePathMismatch,
        Self::SortEvents,
        Self::SortFocuses,
        Self::SplitDefinitions,
        Self::TrailingWhitespace,
    ];

    /// The rule's id, as the rules site names it.
    pub const fn id(self) -> &'static str {
        match self {
            Self::BlankLineSeparators => "blank_line_separators",
            Self::BlankLines => "blank_lines",
            Self::ByteOrderMark => "byte_order_mark",
            Self::DescriptorDuplicateKey => "descriptor_duplicate_key",
            Self::DescriptorSupportedVersion => "descriptor_supported_version",
            Self::DuplicateReplacePath => "duplicate_replace_path",
            Self::FieldOrder => "field_order",
            Self::FinalNewline => "final_newline",
            Self::Indent => "indent",
            Self::JoinShortBlocks => "join_short_blocks",
            Self::LineEndings => "line_endings",
            Self::LocLayout => "loc_layout",
            Self::MissingLocalisation => "missing_localisation",
            Self::NormaliseSpacing => "normalise_spacing",
            Self::RedundantFields => "redundant_fields",
            Self::ReflowComments => "reflow_comments",
            Self::ReplacePathMismatch => "replace_path_mismatch",
            Self::SortEvents => "sort_events",
            Self::SortFocuses => "sort_focuses",
            Self::SplitDefinitions => "split_definitions",
            Self::TrailingWhitespace => "trailing_whitespace",
        }
    }
}

// A bit of a `u64` for each lint, and of a `u32` for each other rule.
const _: () = assert!(
    Lint::ALL.len() <= 64 && Rule::ALL.len() <= 32,
    "Skip holds a bit for each rule"
);

/// The rules `--skip` turns off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Skip {
    /// Bit `l` for the lint `l` (its discriminant).
    lints: u64,
    /// Bit `r` for the rule `r` (its discriminant).
    rules: u32,
}

impl Skip {
    /// No rules.
    #[cfg(test)]
    pub const NONE: Self = Self { lints: 0, rules: 0 };

    /// Whether the rule `id` names is skipped (`false` if it names none).
    pub fn has(self, id: &str) -> bool {
        Self::parse([id])
            .is_ok_and(|one| one.lints & self.lints != 0 || one.rules & self.rules != 0)
    }

    /// Every rule id, sorted.
    pub fn ids() -> Vec<&'static str> {
        let mut ids: Vec<&'static str> = Lint::ALL
            .iter()
            .map(|lint| lint.id())
            .chain(Rule::ALL.iter().map(|rule| rule.id()))
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Whether `lint` is skipped.
    pub const fn lint(self, lint: Lint) -> bool {
        self.lints & (1_u64 << lint as u32) != 0
    }

    /// The rules named by `ids`, or the first id that names no rule.
    pub fn parse<'id, I>(ids: I) -> Result<Self, &'id str>
    where
        I: IntoIterator<Item = &'id str>,
    {
        let mut skip = Self::default();
        for id in ids {
            if let Some(lint) = Lint::ALL.iter().find(|lint| lint.id() == id) {
                skip.lints |= 1_u64 << *lint as u32;
            } else if let Some(rule) = Rule::ALL.iter().find(|rule| rule.id() == id) {
                skip.rules |= 1_u32 << *rule as u32;
            } else {
                return Err(id);
            }
        }
        Ok(skip)
    }

    /// Whether `rule` is skipped.
    pub const fn rule(self, rule: Rule) -> bool {
        self.rules & (1_u32 << rule as u32) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::{Rule, Skip};
    use crate::lint::Lint;

    #[test]
    fn ids_name_their_rules() {
        let skip = Skip::parse(["bare_word", "indent", "missing_localisation"]).unwrap_or_default();
        assert!(skip.lint(Lint::BareWord));
        assert!(!skip.lint(Lint::Misnamed));
        assert!(skip.rule(Rule::Indent) && skip.rule(Rule::MissingLocalisation));
        assert!(!skip.rule(Rule::FieldOrder));
        assert!(skip.has("bare_word") && skip.has("indent") && !skip.has("misnamed"));
        assert!(!skip.has("no_such_rule"));
        assert_eq!(Skip::parse(["indent", "no_such_rule"]), Err("no_such_rule"));
        assert_eq!(Skip::parse([]), Ok(Skip::default()));
    }

    #[test]
    fn every_rule_can_be_skipped_alone() {
        let ids = Skip::ids();
        assert_eq!(ids.len(), Lint::ALL.len() + Rule::ALL.len());
        let mut unique = ids.clone();
        unique.dedup();
        assert_eq!(unique, ids, "ids are unique");
        for lint in Lint::ALL {
            let skip = Skip::parse([lint.id()]).unwrap_or_default();
            assert!(
                Lint::ALL
                    .iter()
                    .all(|&other| skip.lint(other) == (other == lint))
            );
        }
        for rule in Rule::ALL {
            let skip = Skip::parse([rule.id()]).unwrap_or_default();
            assert!(
                Rule::ALL
                    .iter()
                    .all(|&other| skip.rule(other) == (other == rule))
            );
        }
    }
}
