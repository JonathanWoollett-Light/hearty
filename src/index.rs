//! What the mod's scripts define and what they refer to, and the lints that
//! need the whole mod: references to events, focuses, ideas, decisions and
//! modifiers that nothing defines, and definitions made twice.
//!
//! Each script file's definitions and references are collected as the
//! script pass lints it ([`of`], or [`of_unparsable`] for a file that
//! doesn't parse); the base game's definitions are read in the same pass
//! from the files that hold them ([`game_files`], [`game_file`]), less
//! those in the folders the mod's `descriptor.mod` replaces and those the
//! mod overrides with its own ([`drop_overridden`]). [`check`] then looks
//! the references up. A reference is only looked up when the game was read:
//! a mod uses the game's events, ideas and modifiers freely, and without the
//! game they can't be told from undefined ones.
//!
//! References are only taken from where their meaning is certain: the
//! trigger and effect blocks [`crate::walk`] walks, a focus's
//! `prerequisite`, `mutually_exclusive` and `relative_position_id`, the
//! categories of a decisions file and an on_action's `random_events`. A name
//! built at run time (`[ROOT.GetTag]`, `$NAME$`, `@ROOT`, `var:x`) is not
//! checked, and names that differ only in case are taken for the same.

use crate::cst::{self, Block, Document, Span, Value};
use crate::files::ScriptFile;
use crate::lint::{Finding, Lint};
use crate::schema::{EVENT_TYPES, ROOT_FOCUS_KEYS};
use crate::walk::{self, Area};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The fields of the game's scope iterators and effect loops (lowercase):
/// `every_owned_state = { random_select_amount = 2 .. }`,
/// `for_loop_effect = { start = 0 end = 10 .. }`,
/// `any_collection_element = { collection = .. }`, ...
const ITERATOR_FIELDS: &[&str] = &[
    "add",
    "ai_area",
    "array",
    "break",
    "collection",
    "compare",
    "continent",
    "count",
    "display_individual_scopes",
    "end",
    "include_invisible",
    "index",
    "input",
    "original_tag_to_check",
    "prioritize",
    "random_select_amount",
    "start",
    "strategic_region",
    "target",
    "tooltip",
    "value",
    "visible_when_empty",
];

/// Keys of trigger and effect blocks that the game reads but doesn't
/// document (lowercase): `tooltip_evaluation = no_eval`.
const UNDOCUMENTED: &[&str] = &["tooltip_evaluation"];

/// The length of the longest word the game reads in uppercase that a mod
/// may write otherwise: `CONTROLLER`.
const MAX_UPPERCASE_WORD: usize = 10;

/// How many times [`repaired`] mends a file before giving up.
const MAX_REPAIRS: usize = 32;

/// The game's folders that hold the definitions the index knows.
const DEFINING_FOLDERS: &[&str] = &[
    "common/buildings",
    "common/characters",
    "common/decisions",
    "common/dynamic_modifiers",
    "common/ideas",
    "common/ideologies",
    "common/modifiers",
    "common/national_focus",
    "common/opinion_modifiers",
    "common/resources",
    "common/scripted_effects",
    "common/scripted_localisation",
    "common/scripted_triggers",
    "events",
    "history/general",
];

/// A kind of definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// An advisor's `idea_token`, the idea hiring them adds. A character's
    /// instances may share one, so tokens aren't checked for repeats.
    AdvisorToken,
    /// A building, of `common/buildings`: a trigger comparing its level.
    Building,
    /// A character, of `common/characters`: a scope.
    Character,
    Decision,
    DecisionCategory,
    DynamicModifier,
    Event,
    Focus,
    Idea,
    /// An ideology, of `common/ideologies`: a trigger comparing its
    /// popularity.
    Ideology,
    /// A localisation command, `[ROOT.GetName]`: a localisation object the
    /// game documents, or scripted localisation (`defined_text`).
    LocCommand,
    OpinionModifier,
    /// A resource, of `common/resources`: a trigger comparing a state's
    /// amount of it.
    Resource,
    ScriptedEffect,
    ScriptedTrigger,
    /// A static modifier, of `common/modifiers`, as relation modifiers
    /// name.
    StaticModifier,
}

impl Kind {
    /// Whether a second definition of a name of this kind is reported: not
    /// an advisor's token, which a character's roles may share, nor a
    /// character, which `generate_character` may make in many places, nor
    /// the game's database of buildings, ideologies and resources.
    const fn checks_repeats(self) -> bool {
        !matches!(
            self,
            Self::AdvisorToken | Self::Building | Self::Character | Self::Ideology | Self::Resource
        )
    }

    /// The kind as a noun in a message: `opinion modifier`.
    const fn noun(self) -> &'static str {
        match self {
            Self::AdvisorToken => "advisor token",
            Self::Building => "building",
            Self::Character => "character",
            Self::Decision => "decision",
            Self::DecisionCategory => "decision category",
            Self::DynamicModifier => "dynamic modifier",
            Self::Event => "event",
            Self::Focus => "focus",
            Self::Idea => "idea",
            Self::Ideology => "ideology",
            Self::LocCommand => "localisation command",
            Self::OpinionModifier => "opinion modifier",
            Self::Resource => "resource",
            Self::ScriptedEffect => "scripted effect",
            Self::ScriptedTrigger => "scripted trigger",
            Self::StaticModifier => "static modifier",
        }
    }

    /// The lint reporting references to this kind that nothing defines, if
    /// they are looked up.
    const fn undefined(self) -> Option<Lint> {
        match self {
            Self::Decision | Self::DecisionCategory => Some(Lint::UndefinedDecision),
            Self::DynamicModifier | Self::OpinionModifier | Self::StaticModifier => {
                Some(Lint::UndefinedModifier)
            }
            Self::Event => Some(Lint::UndefinedEvent),
            Self::Focus => Some(Lint::UndefinedFocus),
            Self::Idea => Some(Lint::UndefinedIdea),
            Self::LocCommand => Some(Lint::UnknownLocCommand),
            Self::ScriptedEffect => Some(Lint::UnknownEffect),
            Self::ScriptedTrigger => Some(Lint::UnknownTrigger),
            Self::AdvisorToken
            | Self::Building
            | Self::Character
            | Self::Ideology
            | Self::Resource => None,
        }
    }
}

/// A definition or a reference: its kind, name and where the name is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub name: Box<str>,
    pub span: Span,
}

/// What a script file defines and refers to.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FileIndex {
    pub defs: Vec<Item>,
    pub refs: Vec<Item>,
    /// The kinds the file may define, if it couldn't be read: names of
    /// these kinds aren't then looked up, as the file may define any.
    pub unread: &'static [Kind],
    /// The triggers and effects the file uses, each name once.
    pub uses: Vec<Use>,
}

/// A trigger or effect a file uses, with every place it does: a file uses
/// a few hundred names thousands of times, so each is looked up once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub kind: Kind,
    pub name: Box<str>,
    pub spans: Vec<Span>,
}

/// The definitions of the base game's files that the mod doesn't override.
#[derive(Debug, Default)]
pub struct Game {
    files: Vec<GameFile>,
}

impl Game {
    /// The names of `kind` the game defines.
    pub fn names(&self, kind: Kind) -> impl Iterator<Item = &str> {
        self.files
            .iter()
            .flat_map(|file| &file.names)
            .filter(move |(other, _)| *other == kind)
            .map(|(_, name)| &**name)
    }

    /// The game's definitions, of each of its `files` (see [`game_file`]).
    pub const fn new(files: Vec<GameFile>) -> Self {
        Self { files }
    }
}

/// What a file of the base game defines.
#[derive(Debug, Default)]
pub struct GameFile {
    names: Vec<(Kind, Box<str>)>,
    /// As [`FileIndex::unread`].
    unread: &'static [Kind],
}

/// Collects into `items` an item of `kind` for `value` if it is a name
/// fixed in the script (see the module docs).
fn push_name(items: &mut Vec<Item>, src: &str, kind: Kind, value: &Value) {
    let Value::Scalar(scalar) = value else {
        return;
    };
    let name = scalar.unquoted(src);
    let built = name.is_empty()
        || name.contains(['[', '$', '@', '?', ':', ' '])
        || name.parse::<f64>().is_ok();
    if !built {
        items.push(Item {
            kind,
            name: name.into(),
            span: scalar.span,
        });
    }
}

/// The values of `block`'s entries keyed `key`.
fn values<'block>(
    src: &str,
    block: &'block Block,
    key: &str,
) -> impl Iterator<Item = &'block Value> {
    block
        .entries
        .iter()
        .filter(move |entry| entry.key_str(src) == Some(key))
        .map(|entry| &entry.value)
}

/// The block-valued entries of `block`, with their keys.
fn named_blocks<'block>(
    src: &str,
    block: &'block Block,
) -> impl Iterator<Item = (&'block cst::Entry, &'block Block)> {
    block.entries.iter().filter_map(move |entry| {
        let key = entry.key_str(src)?;
        (!key.starts_with('@')).then_some(())?;
        Some((entry, entry.value.as_block()?))
    })
}

/// Collects a definition of `kind` named by `entry`'s key.
fn push_key(items: &mut Vec<Item>, src: &str, kind: Kind, entry: &cst::Entry) {
    if let Some(key) = entry.key {
        let name = key.unquoted(src);
        if !name.is_empty() && !name.contains(['[', '$', '@']) {
            items.push(Item {
                kind,
                name: name.into(),
                span: key.span,
            });
        }
    }
}

/// The focus blocks of `doc`: those of its focus trees and its shared and
/// joint focuses.
fn focuses<'doc>(src: &str, doc: &'doc Document<'_>) -> Vec<&'doc Block> {
    let mut found = Vec::new();
    for (entry, block) in named_blocks(src, &doc.root) {
        match entry.key_str(src) {
            Some("focus_tree") => found.extend(
                named_blocks(src, block)
                    .filter(|(focus, _)| focus.key_str(src) == Some("focus"))
                    .map(|(_, focus)| focus),
            ),
            Some(key) if ROOT_FOCUS_KEYS.contains(&key) => found.push(block),
            _ => {}
        }
    }
    found
}

/// The kinds a script file of `area` may define.
const fn defined_kinds(area: Area) -> &'static [Kind] {
    match area {
        Area::Buildings => &[Kind::Building],
        Area::Characters => &[Kind::AdvisorToken, Kind::Character],
        Area::Ideologies => &[Kind::Ideology],
        Area::Resources => &[Kind::Resource],
        Area::DecisionCategories => &[Kind::DecisionCategory],
        Area::Decisions => &[Kind::Decision],
        Area::DynamicModifiers => &[Kind::DynamicModifier],
        Area::Events => &[Kind::Event],
        Area::Ideas => &[Kind::Idea],
        Area::NationalFocus => &[Kind::Focus],
        Area::OpinionModifiers => &[Kind::OpinionModifier],
        Area::ScriptedEffects => &[Kind::ScriptedEffect],
        Area::ScriptedLocalisation => &[Kind::LocCommand],
        Area::ScriptedTriggers => &[Kind::ScriptedTrigger],
        Area::StaticModifiers => &[Kind::StaticModifier],
        Area::OnActions | Area::Other | Area::Technologies => &[],
    }
}

/// What `doc`, a script file of `area`, defines.
pub fn definitions(doc: &Document<'_>, area: Area) -> Vec<Item> {
    let src = doc.src;
    let mut defs = Vec::new();
    characters(doc, area, &mut defs);
    // Files holding one block of definitions: `buildings = { .. }`, ...
    let one_block = match area {
        Area::Buildings => Some(("buildings", Kind::Building)),
        Area::Characters | Area::Other => Some(("characters", Kind::Character)),
        Area::Ideologies => Some(("ideologies", Kind::Ideology)),
        Area::OpinionModifiers => Some(("opinion_modifiers", Kind::OpinionModifier)),
        Area::Resources => Some(("resources", Kind::Resource)),
        Area::DecisionCategories
        | Area::Decisions
        | Area::DynamicModifiers
        | Area::Events
        | Area::Ideas
        | Area::NationalFocus
        | Area::OnActions
        | Area::ScriptedEffects
        | Area::ScriptedLocalisation
        | Area::ScriptedTriggers
        | Area::StaticModifiers
        | Area::Technologies => None,
    };
    // Files whose every block is a definition.
    let top = match area {
        Area::DecisionCategories => Some(Kind::DecisionCategory),
        Area::DynamicModifiers => Some(Kind::DynamicModifier),
        Area::ScriptedEffects => Some(Kind::ScriptedEffect),
        Area::ScriptedTriggers => Some(Kind::ScriptedTrigger),
        Area::StaticModifiers => Some(Kind::StaticModifier),
        Area::Buildings
        | Area::Characters
        | Area::Decisions
        | Area::Events
        | Area::Ideas
        | Area::Ideologies
        | Area::NationalFocus
        | Area::OnActions
        | Area::OpinionModifiers
        | Area::Other
        | Area::Resources
        | Area::ScriptedLocalisation
        | Area::Technologies => None,
    };
    for (entry, block) in named_blocks(src, &doc.root) {
        let key = entry.key_str(src).unwrap_or_default();
        match (one_block, top) {
            (Some((name, kind)), _) if key == name => {
                for (entry, _) in named_blocks(src, block) {
                    push_key(&mut defs, src, kind, entry);
                }
            }
            // An opinion modifier may also stand alone.
            (Some((_, Kind::OpinionModifier)), _) => {
                push_key(&mut defs, src, Kind::OpinionModifier, entry);
            }
            (_, Some(kind)) => push_key(&mut defs, src, kind, entry),
            _ => nested(src, area, key, block, &mut defs),
        }
    }
    if area == Area::NationalFocus {
        for focus in focuses(src, doc) {
            for id in values(src, focus, "id") {
                push_name(&mut defs, src, Kind::Focus, id);
            }
        }
    }
    defs
}

/// Collects the definitions inside `block`, the top-level `key = { .. }`
/// of a script file of `area`: an event's `id`, the ideas of an `ideas`
/// block's categories, the decisions of a category.
fn nested(src: &str, area: Area, key: &str, block: &Block, defs: &mut Vec<Item>) {
    match area {
        Area::Events if EVENT_TYPES.contains(&key) => {
            for id in values(src, block, "id") {
                push_name(defs, src, Kind::Event, id);
            }
        }
        Area::Ideas if key == "ideas" => {
            for (_, category) in named_blocks(src, block) {
                for (idea, _) in named_blocks(src, category) {
                    push_key(defs, src, Kind::Idea, idea);
                }
            }
        }
        Area::Decisions => {
            for (decision, _) in named_blocks(src, block) {
                push_key(defs, src, Kind::Decision, decision);
            }
        }
        Area::ScriptedLocalisation if key == "defined_text" => {
            for name in values(src, block, "name") {
                push_name(defs, src, Kind::LocCommand, name);
            }
        }
        Area::Buildings
        | Area::Characters
        | Area::DecisionCategories
        | Area::DynamicModifiers
        | Area::Events
        | Area::Ideas
        | Area::Ideologies
        | Area::NationalFocus
        | Area::OnActions
        | Area::OpinionModifiers
        | Area::Other
        | Area::Resources
        | Area::ScriptedEffects
        | Area::ScriptedLocalisation
        | Area::ScriptedTriggers
        | Area::StaticModifiers
        | Area::Technologies => {}
    }
}

/// Collects the characters `doc`, a script file of `area`, makes with
/// `generate_character` (whose `token_base` names one), and the ideas its
/// advisors' `idea_token`s name. (Those of a `characters` block are
/// collected with the file's other definitions.)
fn characters(doc: &Document<'_>, area: Area, defs: &mut Vec<Item>) {
    let src = doc.src;
    if area != Area::Characters && !src.contains("generate_character") {
        return;
    }
    cst::visit_blocks(doc, &mut |_, entry, block| match entry.key_str(src) {
        Some("generate_character") => {
            for token in values(src, block, "token_base") {
                push_name(defs, src, Kind::Character, token);
            }
        }
        _ if area == Area::Characters => {
            for token in values(src, block, "idea_token") {
                push_name(defs, src, Kind::AdvisorToken, token);
            }
        }
        _ => {}
    });
}

/// What `doc`, a script file of `area`, refers to.
pub fn references(doc: &Document<'_>, area: Area) -> (Vec<Item>, Vec<Use>) {
    let src = doc.src;
    let mut refs = Vec::new();
    let mut vocabulary: Vec<(Kind, &str, Span)> = Vec::new();
    walk::walk(doc, area, &mut |node, _| {
        for entry in &node.block.entries {
            if let Some(key) = entry.key_str(src) {
                entry_references(src, key, &entry.value, &mut refs);
                // A comparison may be of a variable's value.
                let compares = entry.op.is_some_and(|op| {
                    !matches!(
                        op.kind,
                        cst::OpKind::Eq | cst::OpKind::EqEq | cst::OpKind::Exists
                    )
                });
                if let (false, Some(kind), Some(scalar)) = (compares, used_as(node, key), entry.key)
                {
                    vocabulary.push((kind, key, scalar.span));
                }
            }
        }
    });
    match area {
        Area::NationalFocus => {
            for focus in focuses(src, doc) {
                for key in ["prerequisite", "mutually_exclusive"] {
                    for block in values(src, focus, key).filter_map(Value::as_block) {
                        for name in values(src, block, "focus") {
                            push_name(&mut refs, src, Kind::Focus, name);
                        }
                    }
                }
                for name in values(src, focus, "relative_position_id") {
                    push_name(&mut refs, src, Kind::Focus, name);
                }
            }
        }
        Area::Decisions => {
            // Each top-level block of a decisions file is a category's.
            for (category, _) in named_blocks(src, &doc.root) {
                push_key(&mut refs, src, Kind::DecisionCategory, category);
            }
        }
        Area::OnActions => {
            for (_, actions) in named_blocks(src, &doc.root)
                .filter(|(entry, _)| entry.key_str(src) == Some("on_actions"))
            {
                for (_, action) in named_blocks(src, actions) {
                    for events in values(src, action, "random_events").filter_map(Value::as_block) {
                        for event in &events.entries {
                            let none = matches!(&event.value, Value::Scalar(scalar)
                                if scalar.unquoted(src) == "0");
                            if !none {
                                push_name(&mut refs, src, Kind::Event, &event.value);
                            }
                        }
                    }
                }
            }
        }
        Area::Characters
        | Area::DecisionCategories
        | Area::DynamicModifiers
        | Area::Events
        | Area::Ideas
        | Area::OpinionModifiers
        | Area::Other
        | Area::ScriptedEffects
        | Area::ScriptedLocalisation
        | Area::ScriptedTriggers
        | Area::StaticModifiers
        | Area::Buildings
        | Area::Ideologies
        | Area::Resources
        | Area::Technologies => {}
    }
    (refs, uses(vocabulary))
}

/// The names of `found`, each with every place it is, in source order.
pub fn uses(mut found: Vec<(Kind, &str, Span)>) -> Vec<Use> {
    // The sort is stable, so each name's places keep their order.
    found.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    found
        .chunk_by(|a, b| (a.0, a.1) == (b.0, b.1))
        .filter_map(|run| {
            let &(kind, name, _) = run.first()?;
            Some(Use {
                kind,
                name: name.into(),
                spans: run.iter().map(|&(.., span)| span).collect(),
            })
        })
        .collect()
}

/// What a `key` in `node`'s block names, if a trigger or an effect: the
/// game's or a scripted one, looked up among both. Not control flow, a
/// scope, a field of the block itself (an iterator's `limit`, a
/// `count_triggers`'s `amount`, ...) or a name made at run time.
fn used_as(node: &walk::Node<'_>, key: &str) -> Option<Kind> {
    let kind = match node.context {
        walk::Context::Trigger => Kind::ScriptedTrigger,
        walk::Context::Effect => Kind::ScriptedEffect,
        walk::Context::Weight => return None,
    };
    if key.contains(['$', '[', '@', ':', '.', '?']) {
        return None;
    }
    // The game reads control flow, scope words and fields in any case
    // (vanilla writes `ELSE_IF`, `OVERLORD` and `originaL_tag_to_check`).
    // Most keys are lowercase, and the uppercase words (`ROOT`, `AND`, a
    // country tag, ...) are short: copies are made only where they may
    // differ. (Copying every key took a quarter of the lint.)
    let lower: Cow<'_, str> = if key.bytes().any(|byte| byte.is_ascii_uppercase()) {
        Cow::Owned(key.to_ascii_lowercase())
    } else {
        Cow::Borrowed(key)
    };
    let upper: Option<String> = (key.len() <= MAX_UPPERCASE_WORD
        && key.bytes().any(|byte| byte.is_ascii_lowercase()))
    .then(|| key.to_ascii_uppercase());
    let variants = || {
        std::iter::once(key)
            .chain((*lower != *key).then_some(&*lower))
            .chain(upper.as_deref())
    };
    // `character` is a unit leader's character, a scope the walk doesn't
    // go into.
    let made =
        lower == "character" || UNDOCUMENTED.contains(&&*lower) || variants().any(walk::is_scope);
    let field = match node.kind {
        walk::Kind::Count => lower == "amount",
        walk::Kind::CustomTooltip => matches!(&*lower, "not_tooltip" | "tooltip"),
        walk::Kind::Iterator => ITERATOR_FIELDS.contains(&&*lower),
        walk::Kind::Option => matches!(
            &*lower,
            "highlight_map_tag" | "name" | "original_recipient_only"
        ),
        walk::Kind::Random => lower == "chance",
        // A bucket's weight may be a variable's name.
        walk::Kind::RandomList => true,
        walk::Kind::WeightModifier => matches!(&*lower, "add" | "base" | "factor"),
        walk::Kind::And
        | walk::Kind::Definition
        | walk::Kind::Else
        | walk::Kind::ElseIf
        | walk::Kind::Hidden
        | walk::Kind::If
        | walk::Kind::Limit
        | walk::Kind::Not
        | walk::Kind::Or
        | walk::Kind::RandomListBucket
        | walk::Kind::Scope => false,
    };
    let structural = variants().any(|key| walk::child(node.context, node.kind, key).is_some());
    (!made && !field && !structural).then_some(kind)
}

/// Collects the references of a trigger or effect `key = value`.
fn entry_references(src: &str, key: &str, value: &Value, refs: &mut Vec<Item>) {
    let block = value.as_block();
    let field = |refs: &mut Vec<Item>, kind: Kind, field: &str| {
        for name in block
            .into_iter()
            .flat_map(|block| values(src, block, field))
        {
            push_name(refs, src, kind, name);
        }
    };
    match key {
        _ if EVENT_TYPES.contains(&key) => {
            push_name(refs, src, Kind::Event, value);
            field(refs, Kind::Event, "id");
        }
        "activate_shine_on_focus"
        | "complete_national_focus"
        | "deactivate_shine_on_focus"
        | "has_completed_focus"
        | "has_shine_effect_on_focus"
        | "unlock_national_focus" => push_name(refs, src, Kind::Focus, value),
        "focus_progress" | "reduce_focus_completion_cost" | "uncomplete_national_focus" => {
            push_name(refs, src, Kind::Focus, value);
            field(refs, Kind::Focus, "focus");
        }
        "has_idea" | "show_ideas_tooltip" => push_name(refs, src, Kind::Idea, value),
        "add_ideas" | "remove_ideas" => {
            push_name(refs, src, Kind::Idea, value);
            for idea in block.into_iter().flat_map(|block| &block.entries) {
                if idea.key.is_none() {
                    push_name(refs, src, Kind::Idea, &idea.value);
                }
            }
        }
        "swap_ideas" => {
            field(refs, Kind::Idea, "remove_idea");
            field(refs, Kind::Idea, "add_idea");
        }
        "add_timed_idea" | "modify_timed_idea" => field(refs, Kind::Idea, "idea"),
        "activate_decision"
        | "activate_mission"
        | "activate_mission_tooltip"
        | "has_active_mission"
        | "has_decision"
        | "remove_decision"
        | "remove_decision_on_cooldown"
        | "remove_mission"
        | "unlock_decision_tooltip" => {
            push_name(refs, src, Kind::Decision, value);
            field(refs, Kind::Decision, "decision");
        }
        "activate_targeted_decision" | "remove_targeted_decision" => {
            field(refs, Kind::Decision, "decision");
        }
        "add_days_mission_timeout" => field(refs, Kind::Decision, "mission"),
        "unlock_decision_category_tooltip" => {
            push_name(refs, src, Kind::DecisionCategory, value);
        }
        "add_opinion_modifier"
        | "has_opinion_modifier"
        | "remove_opinion_modifier"
        | "reverse_add_opinion_modifier" => {
            push_name(refs, src, Kind::OpinionModifier, value);
            field(refs, Kind::OpinionModifier, "modifier");
        }
        "add_relation_modifier" | "has_relation_modifier" | "remove_relation_modifier" => {
            field(refs, Kind::StaticModifier, "modifier");
        }
        "add_dynamic_modifier" | "has_dynamic_modifier" | "remove_dynamic_modifier" => {
            field(refs, Kind::DynamicModifier, "modifier");
        }
        _ => {}
    }
}

/// What `doc`, a script file of `area`, defines and refers to.
pub fn of(doc: &Document<'_>, area: Area) -> FileIndex {
    let (refs, uses) = references(doc, area);
    FileIndex {
        defs: definitions(doc, area),
        refs,
        unread: &[],
        uses,
    }
}

/// What `text`, a script file of `area` that doesn't parse, defines and
/// refers to, read as [`repaired`] mends it; or, if it can't be, the kinds
/// it may define, as [`FileIndex::unread`].
pub fn of_unparsable(text: &str, area: Area) -> FileIndex {
    repaired(text)
        .and_then(|text| Some(of(&cst::parse(&text).ok()?, area)))
        .unwrap_or_else(|| FileIndex {
            unread: defined_kinds(area),
            ..FileIndex::default()
        })
}

/// `text`, a script file that doesn't parse, mended as the game reads it:
/// a `}` closing nothing is skipped and a `{` left open is closed at the end
/// of the file. Its spans are those of `text`: a `}` becomes a space and
/// the closing `}`s go after the end. `None` if it still doesn't parse.
fn repaired(text: &str) -> Option<String> {
    let mut text = text.to_owned();
    for _ in 0..MAX_REPAIRS {
        let Err(err) = cst::parse(&text) else {
            return Some(text);
        };
        match err.message.as_str() {
            "unmatched `}`" if text.get(err.offset..=err.offset) == Some("}") => {
                text.replace_range(err.offset..=err.offset, " ");
            }
            "unclosed `{` at end of file" => text.push_str("\n}"),
            _ => return None,
        }
    }
    None
}

/// The base game's files that hold definitions, at `root`: those of its
/// [`DEFINING_FOLDERS`], but those in the folders the mod replaces
/// (`replaced`, as [`crate::game::replaced_folders`] gives them). Leave out
/// those the mod overrides with [`drop_overridden`], and read the rest with
/// [`game_file`]. `span` is the parent of the spans timing the walk.
pub fn game_files(root: &Path, replaced: &[PathBuf], span: &tracing::Span) -> Vec<ScriptFile> {
    DEFINING_FOLDERS
        .par_iter()
        .flat_map_iter(|folder| crate::files::walk(&root.join(folder), span))
        .filter_map(|found| {
            let relative = found.path.strip_prefix(root).ok()?.to_path_buf();
            let kind = crate::schema::file_kind(&relative)?;
            let in_replaced = relative
                .parent()
                .is_some_and(|folder| replaced.iter().any(|replaced| replaced == folder));
            (!in_replaced).then_some(ScriptFile {
                kind,
                path: found.path,
                relative,
                size: found.size,
            })
        })
        .collect()
}

/// The triggers, effects and localisation objects the game documents, in
/// `documentation/` in `root`, the game's folder: each file's names as one
/// [`GameFile`]. A file that can't be read leaves its kind unread, so names
/// of that kind aren't looked up.
pub fn documented(root: &Path) -> Vec<GameFile> {
    /// Each file, the kind of name it lists, and the lines that are names
    /// (`## has_war`, `**GetName**`).
    type Names = fn(&str) -> Option<&str>;
    const FILES: [(&str, &[Kind], Names); 3] = [
        (
            "triggers_documentation.md",
            &[Kind::ScriptedTrigger],
            |line| line.strip_prefix("## "),
        ),
        (
            "effects_documentation.md",
            &[Kind::ScriptedEffect],
            |line| line.strip_prefix("## "),
        ),
        (
            "loc_objects_documentation.md",
            &[Kind::LocCommand],
            |line| line.strip_prefix("**")?.strip_suffix("**"),
        ),
    ];
    FILES
        .iter()
        .map(|&(name, kinds, names)| {
            let Ok(text) = std::fs::read_to_string(root.join("documentation").join(name)) else {
                return GameFile {
                    names: Vec::new(),
                    unread: kinds,
                };
            };
            GameFile {
                names: text
                    .lines()
                    .filter_map(|line| names(line.trim_end()))
                    .map(str::trim)
                    .filter(|name| !name.is_empty() && !name.contains(' '))
                    .flat_map(|name| kinds.iter().map(move |&kind| (kind, name.into())))
                    .collect(),
                unread: &[],
            }
        })
        .collect()
}

/// Leaves out of `game_files` (see [`game_files`]) those the mod overrides
/// with a file at the same path, in any case: one of `files`, the mod's
/// script files.
pub fn drop_overridden(game_files: &mut Vec<ScriptFile>, files: &[ScriptFile]) {
    let overridden: HashSet<String> = files
        .iter()
        .map(|file| lowercase_path(&file.relative))
        .collect();
    game_files.retain(|file| !overridden.contains(&lowercase_path(&file.relative)));
}

/// What `file`, one of [`game_files`], defines.
pub fn game_file(file: &ScriptFile) -> GameFile {
    let bytes = std::fs::read(&file.path).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let area = Area::of(&file.relative, file.kind);
    let parsed = match cst::parse(&text) {
        Ok(doc) => Some(definitions(&doc, area)),
        Err(_) => {
            repaired(&text).and_then(|text| Some(definitions(&cst::parse(&text).ok()?, area)))
        }
    };
    GameFile {
        names: parsed
            .iter()
            .flatten()
            .map(|def| (def.kind, def.name.clone()))
            .collect(),
        unread: if parsed.is_some() {
            &[]
        } else {
            defined_kinds(area)
        },
    }
}

/// `path` with `/` between its parts, lowercased: how two paths are
/// compared when either may be written in any case.
fn lowercase_path(path: &Path) -> String {
    path.components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
        .to_lowercase()
}

/// The findings of the index's lints: references, in the files of
/// `indexes` (each with its file's index), that neither the mod nor `game`
/// defines, when the game was read; and the mod's definitions made more
/// than once. `paths` are the files' paths relative to the mod's folder,
/// for the messages. Findings carry their file's index.
pub fn check(
    paths: &[&Path],
    indexes: &[&FileIndex],
    game: Option<&Game>,
) -> Vec<(usize, Finding)> {
    // The mod's definitions, by kind and name and then in path and source
    // order (the sort is stable): of each run of one name, all but the
    // first are defined again. (Sorts in parallel beat hashing ~100k names
    // with the standard hasher several times over.)
    let mut defs: Vec<(Kind, &str, usize, &Item)> = indexes
        .iter()
        .enumerate()
        .flat_map(|(file, index)| {
            index
                .defs
                .iter()
                .map(move |def| (def.kind, &*def.name, file, def))
        })
        .collect();
    defs.par_sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let mut findings: Vec<(usize, Finding)> = defs
        .chunk_by(|a, b| (a.0, a.1) == (b.0, b.1))
        .filter(|run| run.first().is_some_and(|first| first.0.checks_repeats()))
        .flat_map(|run| {
            let earlier = run.first().map_or(0, |first| first.2);
            run.iter().skip(1).map(move |&(_, _, file, def)| {
                let path = (earlier != file)
                    .then(|| paths.get(earlier).copied())
                    .flatten();
                (file, duplicate(def, path))
            })
        })
        .collect();
    let Some(game) = game else {
        return findings;
    };
    // Every name defined, the mod's and the game's, sorted and without
    // repeats, to search.
    let mut defined: Vec<(Kind, &str)> = defs
        .iter()
        .map(|&(kind, name, ..)| (kind, name))
        .chain(
            game.files
                .iter()
                .flat_map(|file| &file.names)
                .map(|(kind, name)| (*kind, &**name)),
        )
        .collect();
    defined.par_sort_unstable();
    defined.dedup();
    // The kinds a file that couldn't be read may define.
    let unread: Vec<Kind> = indexes
        .iter()
        .flat_map(|index| index.unread)
        .chain(game.files.iter().flat_map(|file| file.unread))
        .copied()
        .collect();
    let is_undefined = |kind: Kind, name: &str| {
        kind.undefined().is_some()
            && !looked_up(kind)
                .iter()
                .any(|&kind| unread.contains(&kind) || defined.binary_search(&(kind, name)).is_ok())
    };
    let refs: Vec<(usize, &Item)> = indexes
        .iter()
        .enumerate()
        .flat_map(|(file, index)| index.refs.iter().map(move |reference| (file, reference)))
        .collect();
    let uses: Vec<(usize, &Use)> = indexes
        .iter()
        .enumerate()
        .flat_map(|(file, index)| index.uses.iter().map(move |used| (file, used)))
        .collect();
    // Each undefined name, with its file and place.
    let mut undefined: Vec<(usize, Kind, &str, Span)> = refs
        .into_par_iter()
        .filter(|(_, reference)| is_undefined(reference.kind, &reference.name))
        .map(|(file, reference)| (file, reference.kind, &*reference.name, reference.span))
        .collect();
    let unknown: Vec<(usize, &Use)> = uses
        .into_par_iter()
        .filter(|(_, used)| is_undefined(used.kind, &used.name))
        .collect();
    undefined.extend(unknown.into_iter().flat_map(|(file, used)| {
        used.spans
            .iter()
            .map(move |&span| (file, used.kind, &*used.name, span))
    }));
    undefined.sort_by_key(|&(file, _, _, span)| (file, span.start));
    if undefined.is_empty() {
        return findings;
    }
    // A name that differs only in case is taken for the same: the game
    // reads some names so (vanilla fires `NSB_news.1`, defined as
    // `nsb_news.1`), and which isn't known.
    let mut lowercase: Vec<(Kind, String)> = defined
        .par_iter()
        .map(|&(kind, name)| (kind, name.to_lowercase()))
        .collect();
    lowercase.par_sort_unstable();
    for (file, kind, name, span) in undefined {
        let Some(lint) = kind.undefined() else {
            continue;
        };
        let lower = name.to_lowercase();
        let in_any_case = looked_up(kind).iter().any(|&kind| {
            lowercase
                .binary_search_by(|(other_kind, other)| {
                    (*other_kind, other.as_str()).cmp(&(kind, lower.as_str()))
                })
                .is_ok()
        });
        if in_any_case {
            continue;
        }
        let finding = match kind {
            Kind::LocCommand => Finding::new(
                lint,
                span,
                format!("no localisation command `{name}` exists"),
            )
            .help(
                "correct the name: the base game documents no such localisation object, and \
                 neither the mod nor the game defines scripted localisation (`defined_text`) of \
                 that name",
            ),
            Kind::ScriptedEffect | Kind::ScriptedTrigger => {
                let noun = if kind == Kind::ScriptedEffect {
                    "effect"
                } else {
                    "trigger"
                };
                Finding::new(lint, span, format!("no {noun} `{name}` exists")).help(format!(
                    "correct the name: the base game documents no such {noun}, and neither the \
                     mod nor the game defines a scripted {noun} of that name"
                ))
            }
            Kind::AdvisorToken
            | Kind::Building
            | Kind::Character
            | Kind::Decision
            | Kind::DecisionCategory
            | Kind::DynamicModifier
            | Kind::Event
            | Kind::Focus
            | Kind::Idea
            | Kind::Ideology
            | Kind::OpinionModifier
            | Kind::Resource
            | Kind::StaticModifier => {
                let noun = kind.noun();
                Finding::new(lint, span, format!("no {noun} `{name}` is defined")).help(format!(
                    "define the {noun}, or correct the name: neither the mod nor the base game \
                     defines it"
                ))
            }
        };
        findings.push((file, finding));
    }
    findings
}

/// The kinds of definition a reference of `kind` may name: an advisor's
/// token is an idea too.
const fn looked_up(kind: Kind) -> &'static [Kind] {
    match kind {
        Kind::Idea => &[Kind::Idea, Kind::AdvisorToken],
        Kind::AdvisorToken => &[Kind::AdvisorToken],
        Kind::Building => &[Kind::Building],
        Kind::Character => &[Kind::Character],
        Kind::Ideology => &[Kind::Ideology],
        Kind::Resource => &[Kind::Resource],
        Kind::Decision => &[Kind::Decision],
        Kind::DecisionCategory => &[Kind::DecisionCategory],
        Kind::DynamicModifier => &[Kind::DynamicModifier],
        Kind::Event => &[Kind::Event],
        Kind::Focus => &[Kind::Focus],
        Kind::LocCommand => &[Kind::LocCommand],
        Kind::OpinionModifier => &[Kind::OpinionModifier],
        // A character is a scope among triggers and effects; a building,
        // ideology or resource a trigger comparing its amount.
        Kind::ScriptedEffect => &[Kind::ScriptedEffect, Kind::Character],
        Kind::ScriptedTrigger => &[
            Kind::ScriptedTrigger,
            Kind::Character,
            Kind::Building,
            Kind::Ideology,
            Kind::Resource,
        ],
        Kind::StaticModifier => &[Kind::StaticModifier],
    }
}

/// A finding of `def` defined again, first in the file at `path` (or
/// earlier in its own file).
fn duplicate(def: &Item, path: Option<&Path>) -> Finding {
    let noun = def.kind.noun();
    let earlier = path.map_or_else(
        || "earlier in this file".to_owned(),
        |path| format!("in {}", path.display().to_string().replace('\\', "/")),
    );
    Finding::new(
        Lint::DuplicateDefinition,
        def.span,
        format!("the {noun} `{}` is defined already, {earlier}", def.name),
    )
    .help("remove or rename one of them: only one takes effect")
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests fail loudly by design")]
mod tests {
    use super::{FileIndex, Game, GameFile, Kind, check, of, of_unparsable};
    use crate::walk::Area;
    use std::path::Path;

    /// Kinds and names.
    type Named = Vec<(Kind, String)>;

    /// The kinds and names `text`, a file of `area`, defines and refers to,
    /// but the triggers and effects it uses (see [`vocabulary`]).
    fn index(text: &str, area: Area) -> (Named, Named) {
        let doc = crate::cst::parse(text).unwrap();
        let found = of(&doc, area);
        let names = |items: &[super::Item]| {
            items
                .iter()
                .filter(|item| !matches!(item.kind, Kind::ScriptedEffect | Kind::ScriptedTrigger))
                .map(|item| (item.kind, item.name.to_string()))
                .collect()
        };
        (names(&found.defs), names(&found.refs))
    }

    /// The triggers and effects `text`, a file of `area`, uses, in source
    /// order.
    fn vocabulary(text: &str, area: Area) -> Named {
        let doc = crate::cst::parse(text).unwrap();
        let mut found: Vec<(usize, Kind, String)> = of(&doc, area)
            .uses
            .iter()
            .flat_map(|used| {
                used.spans
                    .iter()
                    .map(|span| (span.start, used.kind, used.name.to_string()))
            })
            .collect();
        found.sort();
        found
            .into_iter()
            .map(|(_, kind, name)| (kind, name))
            .collect()
    }

    #[test]
    fn triggers_and_effects_used() {
        let text = "country_event = {\n\tid = ex.1\n\ttrigger = {\n\t\thas_war = yes\n\t\t\
                    ELSE_IF = { limit = { tag = GER } }\n\t\tfascism > 0.5\n\t\t\
                    any_owned_state = { original_tag_to_check = GER infrastructure = 3 }\n\t\t\
                    GER = { exists = yes }\n\t\t$TRIGGER$ = yes\n\t}\n\timmediate = {\n\t\t\
                    random_list = { 10 = { add_stability = 0.1 } my_weight = { } }\n\t\t\
                    every_owned_state = { random_select_amount = 2 add_extra_state_shared_building_slots = 1 }\n\t}\n}\n";
        assert_eq!(
            vocabulary(text, Area::Events),
            named(&[
                (Kind::ScriptedTrigger, "has_war"),
                (Kind::ScriptedTrigger, "infrastructure"),
                (Kind::ScriptedTrigger, "exists"),
                (Kind::ScriptedEffect, "add_stability"),
                (
                    Kind::ScriptedEffect,
                    "add_extra_state_shared_building_slots"
                ),
            ])
        );
    }

    fn named(items: &[(Kind, &str)]) -> Named {
        items
            .iter()
            .map(|&(kind, name)| (kind, name.to_owned()))
            .collect()
    }

    #[test]
    fn events_and_their_fires() {
        let text = "add_namespace = ex\ncountry_event = {\n\tid = ex.1\n\timmediate = {\n\t\t\
                    country_event = ex.2\n\t\tnews_event = { id = ex.3 days = 2 }\n\t\t\
                    country_event = { id = ex.[ROOT.GetTag] }\n\t}\n\toption = {\n\t\t\
                    state_event = ex.4\n\t}\n}\n";
        let (defs, refs) = index(text, Area::Events);
        assert_eq!(defs, named(&[(Kind::Event, "ex.1")]));
        assert_eq!(
            refs,
            named(&[
                (Kind::Event, "ex.2"),
                (Kind::Event, "ex.3"),
                (Kind::Event, "ex.4")
            ])
        );
        let text = "on_actions = {\n\ton_startup = {\n\t\trandom_events = { 100 = ex.5 100 = 0 }\n\t\t\
                    effect = { country_event = ex.6 }\n\t}\n}\n";
        let (_, refs) = index(text, Area::OnActions);
        assert_eq!(refs, named(&[(Kind::Event, "ex.6"), (Kind::Event, "ex.5")]));
    }

    #[test]
    fn focuses() {
        let text = "focus_tree = {\n\tid = tree\n\tfocus = {\n\t\tid = a\n\t}\n\tfocus = {\n\t\t\
                    id = b\n\t\tprerequisite = { focus = a focus = c }\n\t\t\
                    mutually_exclusive = { focus = d }\n\t\trelative_position_id = a\n\t\t\
                    completion_reward = { complete_national_focus = e }\n\t}\n}\n\
                    shared_focus = {\n\tid = s\n\tavailable = { has_completed_focus = b }\n}\n";
        let (defs, refs) = index(text, Area::NationalFocus);
        assert_eq!(
            defs,
            named(&[(Kind::Focus, "a"), (Kind::Focus, "b"), (Kind::Focus, "s")])
        );
        assert_eq!(
            refs,
            named(&[
                (Kind::Focus, "e"),
                (Kind::Focus, "b"),
                (Kind::Focus, "a"),
                (Kind::Focus, "c"),
                (Kind::Focus, "d"),
                (Kind::Focus, "a"),
            ])
        );
    }

    #[test]
    fn ideas_decisions_and_modifiers() {
        let text = "ideas = {\n\tcountry = {\n\t\tuse_list_view = yes\n\t\tex_idea = { }\n\t}\n}\n";
        let (defs, _) = index(text, Area::Ideas);
        assert_eq!(defs, named(&[(Kind::Idea, "ex_idea")]));
        let text = "characters = {\n\tEX_x = {\n\t\tadvisor = { slot = theorist idea_token = ex_token }\n\t}\n}\n";
        let (defs, _) = index(text, Area::Characters);
        assert_eq!(
            defs,
            named(&[(Kind::AdvisorToken, "ex_token"), (Kind::Character, "EX_x")])
        );
        let text = "ex_category = {\n\tex_decision = {\n\t\tcomplete_effect = {\n\t\t\t\
                    add_ideas = { a b }\n\t\t\tremove_ideas = c\n\t\t\t\
                    swap_ideas = { remove_idea = d add_idea = e }\n\t\t\t\
                    add_timed_idea = { idea = f days = 10 }\n\t\t\tactivate_mission = m\n\t\t\t\
                    activate_targeted_decision = { target = GER decision = t }\n\t\t\t\
                    unlock_decision_category_tooltip = cat\n\t\t\t\
                    add_opinion_modifier = { target = GER modifier = o }\n\t\t\t\
                    add_dynamic_modifier = { modifier = dm }\n\t\t\t\
                    has_opinion_modifier = o2\n\t\t}\n\t}\n}\n";
        let (defs, refs) = index(text, Area::Decisions);
        assert_eq!(defs, named(&[(Kind::Decision, "ex_decision")]));
        assert_eq!(
            refs,
            named(&[
                (Kind::Idea, "a"),
                (Kind::Idea, "b"),
                (Kind::Idea, "c"),
                (Kind::Idea, "d"),
                (Kind::Idea, "e"),
                (Kind::Idea, "f"),
                (Kind::Decision, "m"),
                (Kind::Decision, "t"),
                (Kind::DecisionCategory, "cat"),
                (Kind::OpinionModifier, "o"),
                (Kind::DynamicModifier, "dm"),
                (Kind::OpinionModifier, "o2"),
                (Kind::DecisionCategory, "ex_category"),
            ])
        );
        let text = "opinion_modifiers = {\n\tex_opinion = { value = 10 }\n}\n";
        let (defs, _) = index(text, Area::OpinionModifiers);
        assert_eq!(defs, named(&[(Kind::OpinionModifier, "ex_opinion")]));
    }

    #[test]
    fn built_names_are_skipped() {
        let text = "ex = {\n\tcomplete_effect = {\n\t\thas_idea = idea_[ROOT.GetTag]\n\t\t\
                    has_idea = $IDEA$\n\t\tactivate_decision = var:x\n\t}\n}\n";
        let (_, refs) = index(text, Area::Decisions);
        assert_eq!(refs, named(&[(Kind::DecisionCategory, "ex")]));
    }

    /// The messages `check` gives for files of `texts` (path, area and
    /// text), with the game defining `game`.
    fn messages(texts: &[(&str, Area, &str)], game: Option<&[(Kind, &str)]>) -> Vec<String> {
        let indexes: Vec<FileIndex> = texts
            .iter()
            .map(|&(_, area, text)| of(&crate::cst::parse(text).unwrap(), area))
            .collect();
        let paths: Vec<&Path> = texts.iter().map(|&(path, ..)| Path::new(path)).collect();
        let game = game.map(|names| Game {
            files: vec![
                GameFile {
                    names: names
                        .iter()
                        .map(|&(kind, name)| (kind, name.into()))
                        .collect(),
                    unread: &[],
                },
                undocumented(),
            ],
        });
        let indexes: Vec<&FileIndex> = indexes.iter().collect();
        check(&paths, &indexes, game.as_ref())
            .into_iter()
            .map(|(file, finding)| {
                format!(
                    "{}: {} ({})",
                    paths.get(file).copied().unwrap_or(Path::new("?")).display(),
                    finding.message,
                    finding.help.unwrap()
                )
            })
            .collect()
    }

    /// A base game without the documentation of its triggers and effects,
    /// which then aren't looked up.
    fn undocumented() -> GameFile {
        GameFile {
            names: Vec::new(),
            unread: &[Kind::ScriptedEffect, Kind::ScriptedTrigger],
        }
    }

    #[test]
    fn unknown_triggers_and_effects() {
        let events = "country_event = {\n\tid = ex.1\n\ttrigger = {\n\t\thas_war = yes\n\t\t\
                      has_wr = yes\n\t\tex_at_peace = yes\n\t\tfascism > 0.5\n\t}\n\t\
                      immediate = {\n\t\tadd_stability = 0.1\n\t\tadd_stabilty = 0.1\n\t\t\
                      HAS_WAR = yes\n\t}\n}\n";
        let triggers = "ex_at_peace = { has_war = no }\n";
        let indexes = [
            of(&crate::cst::parse(events).unwrap(), Area::Events),
            of(
                &crate::cst::parse(triggers).unwrap(),
                Area::ScriptedTriggers,
            ),
        ];
        let indexes: Vec<&FileIndex> = indexes.iter().collect();
        let paths = [
            Path::new("events/ex.txt"),
            Path::new("common/scripted_triggers/ex.txt"),
        ];
        let documented = GameFile {
            names: vec![
                (Kind::ScriptedTrigger, "has_war".into()),
                (Kind::ScriptedEffect, "add_stability".into()),
            ],
            unread: &[],
        };
        let found: Vec<String> = check(&paths, &indexes, Some(&Game::new(vec![documented])))
            .into_iter()
            .map(|(_, finding)| finding.message)
            .collect();
        // `fascism > 0.5` compares, maybe a variable, and isn't looked up;
        // `has_war` is a trigger, not an effect, whatever its case.
        assert_eq!(
            found,
            [
                "no trigger `has_wr` exists",
                "no effect `add_stabilty` exists",
                "no effect `HAS_WAR` exists",
            ]
        );
    }

    #[test]
    fn unparsable_files_are_mended() {
        // A `}` closing nothing is skipped; a `{` left open is closed.
        let text = "country_event = { id = ex.1 }\n}\ncountry_event = { id = ex.2\n";
        let found = of_unparsable(text, Area::Events);
        let names: Vec<&str> = found.defs.iter().map(|def| &*def.name).collect();
        assert_eq!(names, ["ex.1", "ex.2"]);
        let spans: Vec<&str> = found.defs.iter().map(|def| def.span.text(text)).collect();
        assert_eq!(spans, ["ex.1", "ex.2"]);
        // A file that can't be mended may define anything.
        let found = of_unparsable("= { id = ex.1 }", Area::Events);
        assert_eq!(found.unread, [Kind::Event]);
        let refs = "country_event = {\n\tid = ex.1\n\timmediate = { country_event = ex.2 }\n}\n";
        let indexes = [found, of(&crate::cst::parse(refs).unwrap(), Area::Events)];
        let indexes: Vec<&FileIndex> = indexes.iter().collect();
        let paths = [Path::new("events/a.txt"), Path::new("events/b.txt")];
        let game = Game::new(vec![undocumented()]);
        assert_eq!(check(&paths, &indexes, Some(&game)), []);
    }

    #[test]
    fn undefined_references() {
        let events = "country_event = {\n\tid = ex.1\n\timmediate = {\n\t\tcountry_event = ex.2\n\t\t\
                      country_event = Ex.1\n\t\tcountry_event = vanilla.1\n\t\t\
                      has_idea = missing_idea\n\t}\n}\n";
        let found = messages(
            &[("events/ex.txt", Area::Events, events)],
            Some(&[(Kind::Event, "vanilla.1")]),
        );
        assert_eq!(
            found,
            [
                "events/ex.txt: no event `ex.2` is defined (define the event, or correct the \
                 name: neither the mod nor the base game defines it)",
                "events/ex.txt: no idea `missing_idea` is defined (define the idea, or correct \
                 the name: neither the mod nor the base game defines it)",
            ]
        );
        // Without the game, references aren't looked up.
        assert_eq!(
            messages(&[("events/ex.txt", Area::Events, events)], None),
            Vec::<String>::new()
        );
    }

    #[test]
    fn duplicate_definitions() {
        let a = "country_event = { id = ex.1 }\ncountry_event = { id = ex.2 }\n\
                 country_event = { id = ex.1 }\n";
        let b = "country_event = { id = ex.2 }\n";
        assert_eq!(
            messages(
                &[
                    ("events/a.txt", Area::Events, a),
                    ("events/b.txt", Area::Events, b)
                ],
                None
            ),
            [
                "events/a.txt: the event `ex.1` is defined already, earlier in this file \
                 (remove or rename one of them: only one takes effect)",
                "events/b.txt: the event `ex.2` is defined already, in events/a.txt (remove or \
                 rename one of them: only one takes effect)",
            ]
        );
    }
}

#[cfg(test)]
mod corpus {
    use super::{
        FileIndex, Game, GameFile, check, documented, drop_overridden, game_file, game_files, of,
        of_unparsable,
    };
    use crate::walk::Area;
    use rayon::prelude::*;
    use std::collections::BTreeMap;
    use std::path::Path;

    /// For each `;`-separated root in `HEARTY_CORPUS` (the first the base
    /// game's folder): indexes the root's script files and prints the
    /// findings of the index's lints, with the first root as the base game
    /// (less the folders the root's `descriptor.mod` replaces): each lint's
    /// count, the names found most often and samples spread over the
    /// findings (`HEARTY_CORPUS_SAMPLES` of them, 5 by default).
    ///
    /// Run with `cargo test --release index::corpus -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "needs HEARTY_CORPUS=<game>;<root>;... pointing at HOI4 / mod directories"]
    fn corpus_index() {
        let Ok(roots) = std::env::var("HEARTY_CORPUS") else {
            println!("HEARTY_CORPUS is not set; nothing to check");
            return;
        };
        let samples: usize = std::env::var("HEARTY_CORPUS_SAMPLES")
            .ok()
            .and_then(|samples| samples.parse().ok())
            .unwrap_or(5);
        let roots: Vec<&Path> = roots
            .split(';')
            .map(str::trim)
            .filter(|root| !root.is_empty())
            .map(Path::new)
            .collect();
        let Some(&vanilla) = roots.first() else {
            return;
        };
        let span = tracing::Span::none();
        for &root in &roots {
            let start = std::time::Instant::now();
            let descriptor =
                std::fs::read_to_string(root.join("descriptor.mod")).unwrap_or_default();
            let replaced = crate::game::replaced_folders(&descriptor);
            let mut files = crate::files::scripts(root, &span);
            files.extend(crate::files::localisation(root, &span));
            let mut defining = game_files(vanilla, &replaced, &span);
            drop_overridden(&mut defining, &files);
            let mut definitions: Vec<GameFile> = defining.par_iter().map(game_file).collect();
            definitions.extend(documented(vanilla));
            let base = Game::new(definitions);
            let read_game = start.elapsed();
            let indexes: Vec<FileIndex> = files
                .par_iter()
                .map(|file| {
                    let text = std::fs::read(&file.path).unwrap_or_default();
                    let text = String::from_utf8_lossy(&text);
                    let area = Area::of(&file.relative, file.kind);
                    if file.kind == crate::schema::FileKind::Localisation {
                        let colours = crate::loc_file::Colours::VANILLA;
                        return crate::loc_file::lint_file(&text, "", colours, false).index;
                    }
                    crate::cst::parse(&text).map_or_else(
                        |_| {
                            let index = of_unparsable(&text, area);
                            if !index.unread.is_empty() {
                                println!("    unread: {}", file.relative.display());
                            }
                            index
                        },
                        |doc| of(&doc, area),
                    )
                })
                .collect();
            let paths: Vec<&Path> = files.iter().map(|file| file.relative.as_path()).collect();
            let refs: Vec<&FileIndex> = indexes.iter().collect();
            let findings = check(&paths, &refs, Some(&base));
            println!(
                "{}: {} files, {} definitions, {} references; game read in {read_game:.2?}, all in {:.2?}",
                root.display(),
                files.len(),
                indexes.iter().map(|index| index.defs.len()).sum::<usize>(),
                indexes.iter().map(|index| index.refs.len()).sum::<usize>(),
                start.elapsed()
            );
            let mut by_lint: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for (file, finding) in &findings {
                let path = paths
                    .get(*file)
                    .map_or_else(String::new, |path| path.display().to_string());
                let line = files.get(*file).map_or(0, |file| {
                    let text = std::fs::read(&file.path).unwrap_or_default();
                    let text = String::from_utf8_lossy(&text);
                    text.get(..finding.span.start)
                        .unwrap_or_default()
                        .lines()
                        .count()
                });
                by_lint
                    .entry(finding.lint.id())
                    .or_default()
                    .push(format!("{path}:{line}: {}", finding.message));
            }
            for (id, found) in &by_lint {
                println!("    {id}: {}", found.len());
                let mut names: BTreeMap<&str, usize> = BTreeMap::new();
                for text in found {
                    let name = text.split('`').nth(1).unwrap_or_default();
                    *names.entry(name).or_default() += 1;
                }
                let mut names: Vec<(&str, usize)> = names.into_iter().collect();
                names.sort_by_key(|&(name, count)| (std::cmp::Reverse(count), name));
                let top: Vec<String> = names
                    .iter()
                    .take(
                        std::env::var("HEARTY_CORPUS_NAMES")
                            .ok()
                            .and_then(|names| names.parse().ok())
                            .unwrap_or(8),
                    )
                    .map(|(name, count)| format!("{name}×{count}"))
                    .collect();
                println!("        {} names; most: {}", names.len(), top.join(", "));
                let step = (found.len() / samples.max(1)).max(1);
                for sample in found.iter().step_by(step).take(samples) {
                    println!("        {sample}");
                }
            }
        }
    }
}
