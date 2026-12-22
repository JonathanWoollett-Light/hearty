//! Builds the data of the rules site in `docs/` (`docs/rules.js`) and the
//! README's usage section (`hearty --help`), and checks that the committed
//! copies are up to date, as clippy's `update_lints` does for its lint list.
//! After changing a rule, an option, or what hearty does to one of the
//! examples here, regenerate them with
//!
//! ```text
//! HEARTY_BLESS=1 cargo test --test docs
//! ```
//!
//! and commit `docs/rules.js` and `README.md`. CI does this for Dependabot's
//! pull requests (`.github/workflows/dependabot-regenerate.yml`), since a new
//! dependency can change what hearty prints. Nothing in them is copied by
//! hand:
//! - the redundant fields (one rule on the site, listing them all), the
//!   block kinds with their field orders, the options and the environment
//!   variables come from hearty itself (`hearty --rules-json`, see
//!   `src/docs.rs`);
//! - the prose about the other rules is here, and
//!   [`every_lint_and_change_is_documented`] checks that each lint
//!   diagnostic and each kind of formatting change in `src/` has a rule
//!   describing it;
//! - every example's "after" and output is what hearty makes of its
//!   "before", run on a mod of its own, in colour (`CLICOLOR_FORCE`), with
//!   the ANSI escapes turned into HTML. Each example also checks that hearty
//!   does what it shows: a redundant-field example must be reported by
//!   `--lint` and removed by `--fix`, a formatting example must make exactly
//!   the changes it is about, and what it formats must be formatted already.
//!
//! As in the integration tests, no run of hearty here may reach the
//! network: each lints with a fresh version cache and no steamcmd on `PATH`,
//! and sends its HTTP requests to a proxy on a closed port.

use rayon::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const BINARY: &str = env!("CARGO_BIN_EXE_hearty");

/// Set to `1` to write the site's data rather than check it.
const BLESS_VAR: &str = "HEARTY_BLESS";

/// Branches of the version cache every example lints with: the newest
/// version is 1.17.3.
const CACHED_BRANCHES: &[&str] = &["1.16.1", "1.17.3.0", "public"];

/// The site's data, generated here.
const DATA_FILE: &str = "docs/rules.js";

/// A proxy URL on a port nothing listens on.
const DEAD_PROXY: &str = "http://127.0.0.1:9";

/// The `descriptor.mod` of an example that brings none: up to date with
/// [`CACHED_BRANCHES`].
const DESCRIPTOR: &str = "name=\"Example Mod\"\nsupported_version=\"1.17.*\"\n";

/// Files outside the site whose links into it (to [`SITE_URL`]) must lead
/// somewhere.
const LINKING_FILES: &[&str] = &["README.md", "docs/development.md"];

/// Where the examples' localisation goes.
const LOCALISATION: &str = "localisation/english/example_l_english.yml";

/// The site's page, whose links must all lead somewhere.
const PAGE_FILE: &str = "docs/index.html";

/// The kinds of block a redundant-field rule's example is written in, most
/// familiar first: the first that the rule applies to is used.
const PREFERRED_KINDS: &[&str] = &[
    "focus",
    "decision",
    "event",
    "event_option",
    "idea",
    "focus_tree",
    "decision_category",
    "dynamic_modifier",
    "character",
    "advisor",
    "country_leader",
    "corps_commander",
    "field_marshal",
    "navy_leader",
    "scientist",
    "technology",
    "technology_folder",
    "technology_path",
    "event_desc",
    "focus_offset",
];

/// The script making the rest of the page's anchors and links.
const SCRIPT_FILE: &str = "docs/app.js";

/// The README, whose usage section is `hearty --help`.
const README_FILE: &str = "README.md";

/// What comes before the README's usage: the rest of its code block is
/// `hearty --help`.
const README_USAGE: &str = "## Usage\n\n```text\n";

/// The redundant field whose example the site shows.
const SHOWN_REDUNDANT_FIELD: &str = "redundant_fire_only_once_no";

/// Where the site is published (see `.github/workflows/pages.yml`).
const SITE_URL: &str = "https://jonathanwoollett-light.github.io/hearty/";

/// The mod the overview lints, in `my_mod` beside a fake Hearts of Iron IV.
const OVERVIEW: &[Source] = &[
    Source {
        path: "descriptor.mod",
        shown: true,
        text: "name=\"Example Mod\"\nsupported_version=\"1.16.*\"\n",
    },
    Source {
        path: "events/example.txt",
        shown: true,
        text: "add_namespace = example

country_event = {
	id = example.1
	title = example.1.t
	desc = example.1.d
	fire_only_once = no

	option = {
		name = example.1.a
		add_political_power = 50
	}
}
",
    },
    Source {
        path: LOCALISATION,
        shown: true,
        text: "\u{feff}l_english:
 example.1.t:0 \"The Example Crisis\"
 example.1.d:0 \"Something has happened.\"
",
    },
];

/// The groups of rules, in page order.
const GROUPS: &[Group] = &[
    Group {
        category: "lint",
        id: "localisation",
        intro: "Keys the scripts use that no localisation defines, and mistakes in the mod's \
                localisation files, `localisation/**/*l_<language>.yml`, of every language.",
        name: "Localisation",
    },
    Group {
        category: "lint",
        id: "definitions",
        intro: "What the mod's scripts define and what they name, across all its files, and \
the triggers, effects and localisation commands its scripts and localisation use.

A name is looked up among the mod's definitions and the base game's, less the folders the mod's \
`descriptor.mod` replaces with `replace_path` and the game's files the mod overrides with one at \
the same path. Mods use the game's events, ideas and modifiers freely, so these lints, but \
[duplicate definitions](#duplicate_definition), run only where hearty finds the game (see \
[`--game-dir`](#--game-dir)).

Names are read where their meaning is certain: in the trigger and effect blocks the [lints of \
script the game misreads](#group-misread) walk, a focus's `prerequisite`, `mutually_exclusive` and \
`relative_position_id`, the categories of a decisions file and an on_action's \
`random_events`. A name made when the game runs (`[ROOT.GetTag]`, `$NAME$`, `var:x`) isn't \
checked, and names that differ only in case are taken for the same, as the game reads some of \
them so. A file that doesn't parse is read as the game reads it: a `}` that closes nothing is \
skipped, and a `{` left open is closed at the end of the file. If it still can't be read, the \
names it could define aren't looked up.",
        name: "Definitions",
    },
    Group {
        category: "lint",
        id: "descriptor",
        intro: "Checks of the mod's `descriptor.mod`. They are warnings: unlike missing \
                localisation and redundant fields, they don't make hearty exit with an error. \
                They run on a thread of their own, alongside the rest of the lint.",
        name: "descriptor.mod",
    },
    Group {
        category: "lint",
        id: "redundant",
        intro: "",
        name: "Redundant fields",
    },
    Group {
        category: "lint",
        id: "misread",
        intro: "Script that parses, but that the game ignores or reads otherwise than it looks, \
                usually without a word in `error.log`.\n\nThese lints, and those of the next two \
                groups, look only where the game reads triggers or runs effects: the trigger and \
                effect blocks of events, focuses, decisions, ideas, characters, technologies, \
                dynamic modifiers and on_actions, and every block of `common/scripted_effects/` \
                and `common/scripted_triggers/`. From there they follow control flow (`AND`, \
                `OR`, `NOT`, `if`, `limit`, ...), the game's scope iterators (`any_owned_state`, \
                `every_country`, ...) and scopes (a country tag, a state id, `ROOT`, \
                `FROM.FROM`, `capital_scope`, `event_target:x`, ...). Any other block holds the \
                arguments of a trigger or effect, such as `add_opinion_modifier = { .. }`, and \
                isn't checked as triggers or effects.",
        name: "Script the game misreads",
    },
    Group {
        category: "lint",
        id: "logic",
        intro: "Script that runs, but can't do what it says.",
        name: "Dead logic",
    },
    Group {
        category: "lint",
        id: "simplify",
        intro: "Script that could be shorter with the same meaning. Where the shorter form is \
                certain, [`--fix`](#--fix) writes it.",
        name: "Simplifications",
    },
    Group {
        category: "format",
        id: "sorting",
        intro: "",
        name: "Sorting",
    },
    Group {
        category: "format",
        id: "field_order",
        intro: "",
        name: "Field order",
    },
    Group {
        category: "format",
        id: "blocks",
        intro: "",
        name: "Blocks",
    },
    Group {
        category: "format",
        id: "spacing",
        intro: "",
        name: "Spacing",
    },
    Group {
        category: "format",
        id: "comments",
        intro: "",
        name: "Comments",
    },
    Group {
        category: "format",
        id: "localisation_files",
        intro: "The layout of the mod's localisation files, `localisation/**/*l_<language>.yml`, \
                of every language. [Trailing whitespace](#trailing_whitespace), \
                [line endings](#line_endings) and the [final line break](#final_newline) are \
                fixed in them as in scripts.",
        name: "Localisation files",
    },
];

/// The rules described here, in page order; the redundant-fields rule,
/// whose fields the code describes, goes after the lints'.
const RULES: &[Rule] = &[
    Rule {
        code: &["MissingLocalisation"],
        examples: &[
            Example {
                args: &["--lint"],
                changes: None,
                diagnostics_only: true,
                expect: &["\"example.1.a\" not localised in: english."],
                files: &[
                    Source {
                        path: "events/example.txt",
                        shown: true,
                        text: "add_namespace = example

country_event = {
	id = example.1
	title = example.1.t
	desc = example.1.d
	is_triggered_only = yes

	option = {
		name = example.1.a
		add_political_power = 50
	}
}
",
                    },
                    Source {
                        path: LOCALISATION,
                        shown: true,
                        text: "\u{feff}l_english:
 example.1.t:0 \"The Example Crisis\"
 example.1.d:0 \"Something has happened.\"
",
                    },
                ],
                title: "",
            },
            Example {
                args: &["--lint"],
                changes: None,
                diagnostics_only: true,
                expect: &[
                    "\"EXA_war_economy\" not localised in: english.",
                    "\"EXA_mobilised_tt\" not localised in: english.",
                ],
                files: &[Source {
                    path: "common/ideas/example.txt",
                    shown: true,
                    text: "ideas = {
	country = {
		EXA_war_economy = {
			on_add = {
				custom_effect_tooltip = EXA_mobilised_tt
			}
			modifier = {
				consumer_goods_factor = 0.1
			}
		}
	}
}
",
                }],
                title: "An idea and the tooltip of one of its effects.",
            },
        ],
        fix: Some(false),
        group: "localisation",
        id: "missing_localisation",
        notes: "A value in square brackets (`title = \"[GetTitle]\"`) is scripted localisation, \
                which the game evaluates in place of a key, so it isn't reported; nor is a \
                tooltip or idea `name` that is raw text (with a space), a formatter \
                (`idea_desc|my_idea`) or a scripted effect's parameter (`$KEY$`). Decisions and \
                decision categories aren't checked: a category's `visible` often keeps it and \
                its decisions from the player (the AI's, a debug one), so many rightly have no \
                localisation. Each missing key is reported once, in the first file (in path \
                order) that uses it, where that file defines it. The first {{max_shown}} are \
                shown in full and the rest counted.",
        summary: "A localisation key that an event, focus, technology, idea, dynamic or opinion \
                  modifier, or custom tooltip uses but no localisation file defines.",
        title: "Missing localisation",
        what: "Reports each localisation key the mod's scripts use that no localisation file \
               of a checked language defines:

- an event's `title`, `desc` and option `name`s, in `events/*.txt`, unless the event is \
`hidden = yes`;
- a focus's `id`, or its `text` if it has one (the key the game shows in its place), in a focus \
tree or a shared or joint focus, in `common/national_focus/*.txt`;
- every technology, in `common/technologies/*.txt`;
- every idea, or its `name` if it has one, in `common/ideas/*.txt`, but those of \
`hidden_ideas` and of the advisor slots (`political_advisor`, `theorist`, `high_command`, \
`army_chief`, `navy_chief`, `air_chief`), whose advisors are named by their characters;
- every dynamic modifier with an `icon`, in `common/dynamic_modifiers/*.txt` (the game shows \
only those);
- every opinion modifier, in `common/opinion_modifiers/*.txt`;
- the key of a `custom_effect_tooltip`, and the `tooltip` and `not_tooltip` of a \
`custom_trigger_tooltip` or `custom_override_tooltip`, wherever the game reads triggers or \
effects, written plain or as a block's `localization_key`.

Localisation is read from the files anywhere under `localisation/` (`replace/` included) whose \
names end with `l_<language>.yml`, for the languages checked: English, unless \
[`--lang`](#--lang) or [`--all`](#--all) say otherwise.

The base game's localisation counts too, since most mods reuse vanilla's events, focuses and \
ideas, except in the folders the mod's `descriptor.mod` replaces with `replace_path`. hearty \
finds Hearts of Iron IV in your Steam libraries, or takes its folder from \
[`--game-dir`](#--game-dir) or [`HEARTY_GAME_DIR`](#HEARTY_GAME_DIR). Where the game isn't \
installed, as in CI, keys only the base game defines are reported too, and the output says so.",
        why: "The game shows a missing key as the key itself (`example.1.a`), in every language \
              that lacks it.",
    },
    Rule {
        code: &["LocHeader"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["the header is `l_german:`, but the file's name says it holds english"],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "\u{feff}l_german:
 example.1.t:0 \"The Example Crisis\"
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "localisation",
        id: "loc_header",
        notes: "Blank lines and comments may come before the header. A version number after the \
                header's colon (`l_english:0`) is allowed.",
        summary: "A localisation file whose header doesn't name the language of its file name.",
        title: "Localisation header",
        what: "Checks that the first line of each localisation file, blank lines and comments \
               aside, is the header naming the language its file name ends with: `l_english:` \
               for `*l_english.yml`.",
        why: "A file whose name and header disagree is most often a copy made for a translation \
              that never happened, or a file renamed without its header. The game expects the \
              two to agree, and one of the languages goes without the file's keys.",
    },
    Rule {
        code: &["LocLine"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &[
                "the value of `example.1.t` has no closing quote",
                "`example.1.d` has no value",
                "this text follows the closing quote of `example.1.a`, so the game drops it",
            ],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "\u{feff}l_english:
 example.1.t:0 \"The Example Crisis
 example.1.d:0
 example.1.a:0 \"Our answer is \"no\" for now.
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "localisation",
        id: "loc_line",
        notes: "A value may hold quotes of its own (`\"He said \"no\".\"`), since the game reads \
                to the line's last quote, and a comment may follow a value.",
        summary: "A line of a localisation file that isn't a key and a value in double quotes.",
        title: "Broken localisation line",
        what: "Reports each line after the header that is neither blank, a comment, nor \
               ` key:0 \"value\"`: a value missing its closing quote or its quotes altogether, a \
               key with no value, text after a value's closing quote, and a line that isn't a \
               key and a colon at all, such as a key with a space before its colon or after a \
               non-breaking space.",
        why: "The game reads a value from its opening quote to the last quote of its line, and a \
              value can't span lines. A line it can't read so is skipped or misread: its key \
              goes missing, takes in the next lines, or loses the end of its text.",
    },
    Rule {
        code: &["LocColourCode"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &[
                "`§c` isn't a colour the game or the mod defines",
                "this `§` has no colour after it",
            ],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "\u{feff}l_english:
 example.1.t:0 \"§cWar§! in Europe\"
 example.1.d:0 \"Gain §G5%§ stability.\"
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "localisation",
        id: "loc_colour_code",
        notes: "The base game's colours ({{vanilla_colours}}) are known even where the game \
                isn't installed. A value of a lone `§`, which the base game uses to show \
                nothing, isn't reported.",
        summary: "A `§` that neither starts a colour nor ends one.",
        title: "Colour code",
        what: "Reports each `§` in a value that isn't followed by `!` (ending a colour), another \
               `§` (a `§` shown as it is), `[` (a colour a command gives) or a colour: a key of \
               a `textcolors` block in the `interface/*.gfx` files of the game or the mod.",
        why: "A `§` before a space or the end of the value, most often `§` typed for `§!`, ends \
              no colour, so the colour runs on; a character that isn't a colour, often a letter \
              typed on another keyboard layout or `！` for `!`, colours nothing.",
    },
    Rule {
        code: &["LocBracket"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["this `[` is never closed, so the game shows the text after it as is"],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "\u{feff}l_english:
 example.1.d:0 \"[FROM.GetNameDef has invited us to their faction.\"
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "localisation",
        id: "loc_bracket",
        notes: "",
        summary: "A `[` or `]` in a value with no partner.",
        title: "Unpaired bracket",
        what: "Reports each `[` in a value that no `]` closes, and each `]` that closes no `[`.",
        why: "Square brackets hold the commands the game replaces with text, such as \
              `[ROOT.GetName]`. With one of the pair missing, most often a forgotten `]`, \
              players see the command as it is written.",
    },
    Rule {
        code: &["LocPlaceholder"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`TODO` stands in for text not yet written"],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "\u{feff}l_english:
 example.1.t:0 \"The Example Crisis\"
 example.1.d:0 \"TODO\"
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "localisation",
        id: "loc_placeholder",
        notes: "Only a value that is nothing but the word is reported, so text that merely uses \
                it isn't.",
        summary: "A value that only stands in for text not yet written.",
        title: "Placeholder text",
        what: "Reports each value that is nothing but {{placeholders}}, in any case.",
        why: "Players see the placeholder as it is: it was left for text that was never \
              written.",
    },
    Rule {
        code: &["LocSpelling"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`goverment` is misspelt", "`the` is written twice"],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "\u{feff}l_english:
 example.1.t:0 \"The Example Crisis\"
 example.1.d:0 \"The goverment must act on the the reports.\"
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "localisation",
        id: "loc_spelling",
        notes: "The list holds only words misspelt in every sense: none is an English word, a \
                spelling some dictionaries accept (`acknowledgement`), or a word of another \
                language whose names turn up in English text (`agression` is French). The \
                misspellings, matched in any case and with or without `'s`, are any of \
                {{misspellings}}.",
        summary: "A common misspelling, or a word written twice, in English localisation.",
        title: "Misspelling",
        what: "Reports, in the values of English localisation files, words from a list of \
               common misspellings (`seperate`, `goverment`, `recieve`, ...), and \
               {{doubled_words}} written twice in a row. The commands in square brackets, \
               `$KEY$` references, `£icon£` icons and colour codes aren't read as words.",
        why: "These are typos wherever they appear, so each one found is worth fixing; a spell \
              checker run over a whole mod finds them only among thousands of names it doesn't \
              know.",
    },
    Rule {
        code: &["UnusedLocalisation"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["nothing uses the localisation key `example.1.b`"],
            files: &[
                Source {
                    path: "events/example.txt",
                    shown: true,
                    text: "add_namespace = example

country_event = {
	id = example.1
	title = example.1.t
	desc = example.1.d
	is_triggered_only = yes

	option = {
		name = example.1.a
		add_political_power = 50
	}
}
",
                },
                Source {
                    path: LOCALISATION,
                    shown: true,
                    text: "\u{feff}l_english:
 example.1.t:0 \"The Example Crisis\"
 example.1.d:0 \"Something has happened.\"
 example.1.a:0 \"Very well.\"
 example.1.b:0 \"We refuse.\"
",
                },
                Source {
                    path: "../game/localisation/english/vanilla_l_english.yml",
                    shown: false,
                    text: "\u{feff}l_english:\n VANILLA_KEY:0 \"From the base game\"\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "localisation",
        id: "unused_localisation",
        notes: "A key counts as used if its name, in any case, is written anywhere in the \
mod's text files outside `localisation/` (its `common/`, `events/` and `history/` files, its \
`interface/*.gui` and `*.gfx`, `music/`, `tutorial/` and `map/strategicregions/`; comments aside), \
or nested in a localisation value as `$KEY$`. A key the base game's localisation defines too is \
used by the game, which the mod overrides, and counts as a name, as does each modifier the \
game's `documentation/modifiers_documentation.md` lists. The game builds keys from names, so a \
key also counts as used if it is:

- a name followed by parts the game adds: `_desc`, `_DEF`, `_ADJ`, `_short`, `_long`, \
`_plural`, `_noun`, `_party`, `_name`, `_subject`, an ideology or an autonomy state, as in \
`my_focus_desc`, `GER_DEF` and `GER_fascism_party_long`;
- a name of four characters or more followed by one more part of any kind, as in `my_idea_tt`;
- one of those, or a name, after one or two country tags, as the game looks up a country's own \
name for a piece of equipment (`GER_infantry_equipment_1_short`) and a subject's for its \
overlord (`SOV_GER_autonomy_reichskommissariat_DEF`);
- a game rule's key (`RULE_<rule>`, `RULE_OPTION_<option>`, ...), a war's between two countries \
(`WAR_NAME_<TAG>_<TAG>`, `CIVIL_WAR_NAME_<TAG>_<TAG>`) or a country's divisions' \
(`UNIT_GENERIC_NAME_<TAG>`);
- a name ending in a number that is written, as in `STATE_12` or `VICTORY_POINTS_3360`;
- matched by a name the mod builds as it runs, `[ROOT.GetTag]_mobilised_tt` or a scripted \
effect's `my_$NAME$_tt`, or by a family of modifiers the game documents, \
`module_<EquipmentModule>_design_cost_factor`.

Without the game, a key the mod overrides can't be told from one nothing uses, so this lint runs \
only where hearty finds the game (see [`--game-dir`](#--game-dir)). Only the files of the checked \
languages are read (see [`--lang`](#--lang)), and each definition of an unused key is reported. \
The first {{max_shown}} are shown in full and the rest counted.",
        summary: "A localisation key that nothing in the mod uses.",
        title: "Unused localisation",
        what: "Reports each key of the mod's localisation files that no script, interface file \
               or other localisation uses, and that the game doesn't build from a name the mod \
               writes.",
        why: "Players never see it. It is usually left over from an event option, focus or \
              idea that was renamed or removed, or a typo in a key's name, which leaves the key \
              the scripts use missing too.",
    },
    Rule {
        code: &["UndefinedEvent"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["no event `example.2` is defined"],
            files: &[
                Source {
                    path: "events/example.txt",
                    shown: true,
                    text: "add_namespace = example

country_event = {
	id = example.1
	hidden = yes
	is_triggered_only = yes

	immediate = {
		country_event = generic.1 # the base game's
		country_event = { id = example.2 days = 7 }
	}
}
",
                },
                Source {
                    path: "../game/events/generic.txt",
                    shown: false,
                    text: "add_namespace = generic\ncountry_event = { id = generic.1 hidden = yes }\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "undefined_event",
        notes: "",
        summary: "An event fired that neither the mod nor the base game defines.",
        title: "Undefined event",
        what: "Reports an event fired with `country_event`, `news_event`, `state_event`, \
               `unit_leader_event` or `operative_leader_event`, or named in an on_action's \
               `random_events`, that no `events/*.txt` file of the mod or the base game defines.",
        why: "Nothing fires: whatever the event was to do never happens.",
    },
    Rule {
        code: &["UndefinedFocus"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["no focus `EXA_rearm` is defined"],
            files: &[
                Source {
                    path: "common/decisions/example.txt",
                    shown: true,
                    text: "EXA_category = {
	EXA_raise_funds = {
		available = {
			has_completed_focus = EXA_rearm
		}
		complete_effect = {
			add_political_power = 50
		}
	}
}
",
                },
                Source {
                    path: "../game/events/generic.txt",
                    shown: false,
                    text: "add_namespace = generic\ncountry_event = { id = generic.1 hidden = yes }\n",
                },
                Source {
                    path: "common/decisions/categories/example.txt",
                    shown: false,
                    text: "EXA_category = { }\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "undefined_focus",
        notes: "",
        summary: "A focus named that neither the mod nor the base game defines.",
        title: "Undefined focus",
        what: "Reports a focus that `has_completed_focus`, `complete_national_focus`, \
               `unlock_national_focus`, `uncomplete_national_focus`, `focus_progress`, \
               `reduce_focus_completion_cost` or a shine effect names, or that a focus's \
               `prerequisite`, `mutually_exclusive` or `relative_position_id` names, where no \
               focus tree or shared or joint focus of the mod or the base game has that `id`.",
        why: "A trigger on it is never true, an effect on it does nothing, and a prerequisite on \
              it can never be met.",
    },
    Rule {
        code: &["UndefinedIdea"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["no idea `EXA_war_ecomony` is defined"],
            files: &[
                Source {
                    path: "common/decisions/example.txt",
                    shown: true,
                    text: "EXA_category = {
	EXA_mobilise = {
		complete_effect = {
			add_ideas = EXA_war_ecomony
		}
	}
}
",
                },
                Source {
                    path: "../game/events/generic.txt",
                    shown: false,
                    text: "add_namespace = generic\ncountry_event = { id = generic.1 hidden = yes }\n",
                },
                Source {
                    path: "common/decisions/categories/example.txt",
                    shown: false,
                    text: "EXA_category = { }\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "undefined_idea",
        notes: "",
        summary: "An idea named that neither the mod nor the base game defines.",
        title: "Undefined idea",
        what: "Reports an idea that `has_idea`, `add_ideas`, `remove_ideas`, `swap_ideas`, \
               `add_timed_idea`, `modify_timed_idea` or `show_ideas_tooltip` names, where no \
               `common/ideas/*.txt` file of the mod or the base game defines it and no \
               character's advisor has it as its `idea_token`.",
        why: "Adding it adds nothing, and `has_idea` on it is never true.",
    },
    Rule {
        code: &["UndefinedDecision"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &[
                "no decision category `EXA_category` is defined",
                "no decision `EXA_hold_elections` is defined",
            ],
            files: &[
                Source {
                    path: "common/decisions/example.txt",
                    shown: true,
                    text: "EXA_category = {
	EXA_call_elections = {
		complete_effect = {
			activate_mission = EXA_hold_elections
		}
	}
}
",
                },
                Source {
                    path: "../game/events/generic.txt",
                    shown: false,
                    text: "add_namespace = generic\ncountry_event = { id = generic.1 hidden = yes }\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "undefined_decision",
        notes: "",
        summary: "A decision, mission or decision category named that neither the mod nor the \
                  base game defines.",
        title: "Undefined decision",
        what: "Reports a decision or mission that `activate_decision`, `activate_mission`, \
               `activate_targeted_decision`, `has_decision`, `has_active_mission`, \
               `remove_decision`, `remove_mission`, `remove_targeted_decision`, \
               `remove_decision_on_cooldown`, `add_days_mission_timeout` or a tooltip names, where \
               no `common/decisions/*.txt` file of the mod or the base game defines it; and a \
               decision category that a decisions file puts its decisions in, or that \
               `unlock_decision_category_tooltip` names, where no \
               `common/decisions/categories/*.txt` file defines it.",
        why: "An effect on a decision nobody defines does nothing, and a trigger on it is never \
              true. Decisions in a category nobody defines are never shown.",
    },
    Rule {
        code: &["UndefinedModifier"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["no opinion modifier `EXA_trade_partner` is defined"],
            files: &[
                Source {
                    path: "common/decisions/example.txt",
                    shown: true,
                    text: "EXA_category = {
	EXA_open_trade = {
		complete_effect = {
			add_opinion_modifier = {
				target = GER
				modifier = EXA_trade_partner
			}
		}
	}
}
",
                },
                Source {
                    path: "../game/events/generic.txt",
                    shown: false,
                    text: "add_namespace = generic\ncountry_event = { id = generic.1 hidden = yes }\n",
                },
                Source {
                    path: "common/decisions/categories/example.txt",
                    shown: false,
                    text: "EXA_category = { }\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "undefined_modifier",
        notes: "",
        summary: "An opinion, static or dynamic modifier named that neither the mod nor the \
                  base game defines.",
        title: "Undefined modifier",
        what: "Reports an opinion modifier that `add_opinion_modifier`, \
               `reverse_add_opinion_modifier`, `has_opinion_modifier` or \
               `remove_opinion_modifier` names, where no `common/opinion_modifiers/*.txt` file of \
               the mod or the base game defines it; a static modifier that \
               `add_relation_modifier`, `has_relation_modifier` or `remove_relation_modifier` \
               names, where no `common/modifiers/*.txt` file does; and a dynamic modifier that \
               `add_dynamic_modifier`, `has_dynamic_modifier` or `remove_dynamic_modifier` names, \
               where no `common/dynamic_modifiers/*.txt` file does.",
        why: "Adding it adds nothing, and a trigger on it is never true.",
    },
    Rule {
        code: &["UnknownTrigger"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["no trigger `has_goverment` exists"],
            files: &[
                Source {
                    path: "events/example.txt",
                    shown: true,
                    text: "add_namespace = example

country_event = {
	id = example.1
	hidden = yes

	trigger = {
		has_war = no
		has_goverment = fascism
	}

	immediate = {
		add_political_power = 50
	}
}
",
                },
                Source {
                    path: "../game/documentation/triggers_documentation.md",
                    shown: false,
                    text: "# Triggers\n\n## has_war\n\n## has_government\n",
                },
                Source {
                    path: "../game/documentation/effects_documentation.md",
                    shown: false,
                    text: "# Effects\n\n## add_political_power\n\n## add_stability\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "unknown_trigger",
        notes: "A trigger is known if the game's `documentation/triggers_documentation.md` \
                lists it, if the mod or the game defines a scripted trigger of that name, or if \
                it names a character (a scope), or a building, ideology or resource (whose \
                amount it compares). Control flow and scopes are read as the game reads them, in \
                any case. Not checked: a comparison with `<` or `>`, which may be of a \
                variable; a name made when the game runs; and the fields of a block (an \
                iterator's `limit` or `tooltip`, a `count_triggers`'s `amount`, ...). Where the \
                game's folder has no documentation, triggers aren't looked up.",
        summary: "A trigger that neither the game, the mod nor the game's scripted triggers \
                  define.",
        title: "Unknown trigger",
        what: "Reports a key, among the triggers of a block the [lints of script the game \
               misreads](#group-misread) walk, that is no trigger the game knows.",
        why: "The game can't check a trigger it doesn't know: it logs an error and the \
              condition is lost. It is usually a misspelling, an effect written among \
              triggers, or a scripted trigger that was renamed or removed.",
    },
    Rule {
        code: &["UnknownEffect"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["no effect `add_stabilty` exists"],
            files: &[
                Source {
                    path: "events/example.txt",
                    shown: true,
                    text: "add_namespace = example

country_event = {
	id = example.1
	hidden = yes

	immediate = {
		add_political_power = 50
		add_stabilty = 0.05
	}
}
",
                },
                Source {
                    path: "../game/documentation/triggers_documentation.md",
                    shown: false,
                    text: "# Triggers\n\n## has_war\n\n## has_government\n",
                },
                Source {
                    path: "../game/documentation/effects_documentation.md",
                    shown: false,
                    text: "# Effects\n\n## add_political_power\n\n## add_stability\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "unknown_effect",
        notes: "An effect is known if the game's `documentation/effects_documentation.md` \
                lists it, if the mod or the game defines a scripted effect of that name, or if \
                it names a character (a scope). Control flow and scopes are read as the game \
                reads them, in any case. Not checked: a name made when the game runs, the \
                buckets of a `random_list` (whose weight may be a variable) and the fields of \
                a block (an iterator's `limit`, a `random`'s `chance`, an option's `name`, \
                ...). Where the game's folder has no documentation, effects aren't looked up.",
        summary: "An effect that neither the game, the mod nor the game's scripted effects \
                  define.",
        title: "Unknown effect",
        what: "Reports a key, among the effects of a block the [lints of script the game \
               misreads](#group-misread) walk, that is no effect the game knows.",
        why: "The game can't run an effect it doesn't know: it logs an error and the change \
              never happens. It is usually a misspelling, a trigger or a field written among \
              effects (`days = 20` beside an event rather than in it), or a scripted effect \
              that was renamed or removed.",
    },
    Rule {
        code: &["UnknownLocCommand"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["no localisation command `GetNmae` exists"],
            files: &[
                Source {
                    path: LOCALISATION,
                    shown: true,
                    text: "\u{feff}l_english:
 example.1.t:0 \"The [ROOT.GetAdjective] Crisis\"
 example.1.d:0 \"[ROOT.GetNmae] faces [GetCrisisName].\"
",
                },
                Source {
                    path: "common/scripted_localisation/example.txt",
                    shown: true,
                    text: "defined_text = {
	name = GetCrisisName
	text = {
		localization_key = example_crisis_name
	}
}
",
                },
                Source {
                    path: "../game/documentation/loc_objects_documentation.md",
                    shown: false,
                    text: "# Localization Objects\n\n## Country\n\n### Properties\n\
                           **GetName**\n\n**GetAdjective**\n",
                },
                Source {
                    path: "events/example.txt",
                    shown: false,
                    text: "add_namespace = example\ncountry_event = { id = example.1 title = \
                           example.1.t desc = example.1.d is_triggered_only = yes }\n",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "unknown_loc_command",
        notes: "A command is known if the game's `documentation/loc_objects_documentation.md` \
                lists it, or if the mod or the game defines scripted localisation \
                (`defined_text`, in `common/scripted_localisation`) of that name, in any case. \
                Only the name a command ends with is looked up: what comes before it names a \
                scope, which may be a country tag, a state, an event target or a variable. Not \
                checked: a variable (`[?x]`), a command built with `$KEY$` or `@`, and a plain \
                word in brackets, all lowercase or uppercase or capitalised (`[TODO]`, \
                `[Redacted]`), which may be text meant to be shown. Every language's files are \
                checked. Where the game's folder has no documentation, commands aren't looked \
                up.",
        summary: "A localisation command that the game doesn't document and no scripted \
                  localisation defines.",
        title: "Unknown localisation command",
        what: "Reports the name of a command in square brackets in a localisation value, \
               `GetNmae` of `[ROOT.GetNmae]`, that is neither a localisation object the game \
               knows nor scripted localisation.",
        why: "The game can't evaluate a command it doesn't know, so players see an error in \
              place of the text. It is usually a misspelling, a command that only exists in \
              another Paradox game, scripted localisation that was renamed or removed (often \
              left behind in translations), or a localisation key written in brackets, which \
              only `$KEY$` nests.",
    },
    Rule {
        code: &["DuplicateDefinition"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["the scripted trigger `EXA_is_at_peace` is defined already, in \
                       common/scripted_triggers/a.txt"],
            files: &[
                Source {
                    path: "common/scripted_triggers/a.txt",
                    shown: true,
                    text: "EXA_is_at_peace = {
	has_war = no
}
",
                },
                Source {
                    path: "common/scripted_triggers/b.txt",
                    shown: true,
                    text: "EXA_is_at_peace = {
	has_war = no
	has_civil_war = no
}
",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "definitions",
        id: "duplicate_definition",
        notes: "Each definition after the first, in path order, is reported. The base game's \
                definitions aren't counted: a mod overriding them is how it changes the game. \
                Nor are advisors' `idea_token`s, which a character's roles may share. This lint \
                runs whether or not the game is found.",
        summary: "An event, focus, idea, decision, decision category, modifier, scripted \
                  effect or scripted trigger the mod defines twice.",
        title: "Duplicate definition",
        what: "Reports a name the mod defines again: an event's `id`, a focus's `id` in a focus \
               tree or a shared or joint focus, an idea, a decision, a decision category, an \
               opinion, static or dynamic modifier, a scripted effect or a scripted trigger \
               that another definition of the same kind, in the same file or another, has \
               already.",
        why: "Only one of them takes effect, and which depends on the order the game reads the \
              files in: the other is dead code, or a copy that was meant to be renamed.",
    },
    Rule {
        code: &["DuplicateDescriptorKey"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["duplicate key \"name\" in descriptor.mod."],
            files: &[Source {
                path: "descriptor.mod",
                shown: true,
                text: "version=\"1.0\"
name=\"Example Mod\"
tags={
	\"Gameplay\"
}
name=\"Example Mod (beta)\"
supported_version=\"1.17.*\"
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "descriptor",
        id: "descriptor_duplicate_key",
        notes: "`replace_path` may repeat; the same path twice is \
                [Duplicate replace_path](#duplicate_replace_path).",
        summary: "A key that `descriptor.mod` gives more than once.",
        title: "Duplicate key in descriptor.mod",
        what: "Reports a key that `descriptor.mod` gives twice or more, such as two `name`s.",
        why: "Only one of the values can take effect, so the others are at best dead weight, and \
              which one wins is easy to get wrong.",
    },
    Rule {
        code: &["DuplicateReplacePath"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["replace_path \"common/ideas\" appears more than once in descriptor.mod."],
            files: &[Source {
                path: "descriptor.mod",
                shown: true,
                text: "version=\"1.0\"
name=\"Example Mod\"
replace_path=\"common/ideas\"
replace_path=\"history/states\"
replace_path=\"common/ideas/\"
supported_version=\"1.17.*\"
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "descriptor",
        id: "duplicate_replace_path",
        notes: "Paths are compared without the slashes around them, as the game reads them, so \
                `common/ideas` and `common/ideas/` are the same folder.",
        summary: "A folder that `replace_path` replaces twice.",
        title: "Duplicate replace_path",
        what: "Reports a `replace_path` that `descriptor.mod`, or a launcher `.mod` file beside it, \
               gives twice.",
        why: "The second does nothing the first didn't, and a list with repeats is harder to keep \
              in step with the launcher file's.",
    },
    Rule {
        code: &["ReplacePathMismatch"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["replace_path \"history/states\" is in descriptor.mod but not in example.mod."],
            files: &[
                Source {
                    path: "descriptor.mod",
                    shown: true,
                    text: "version=\"1.0\"
name=\"Example Mod\"
replace_path=\"common/ideas\"
replace_path=\"history/states\"
supported_version=\"1.17.*\"
",
                },
                Source {
                    path: "example.mod",
                    shown: true,
                    text: "version=\"1.0\"
name=\"Example Mod\"
replace_path=\"common/ideas\"
supported_version=\"1.17.*\"
path=\"mod/example\"
",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "descriptor",
        id: "replace_path_mismatch",
        notes: "Every `.mod` file in the mod's folder but `descriptor.mod` is taken for a launcher \
                file. Paths are compared as in \
                [Duplicate replace_path](#duplicate_replace_path).",
        summary: "A `replace_path` that `descriptor.mod` and a launcher `.mod` file beside it don't \
                  both give.",
        title: "replace_path out of step",
        what: "Compares the `replace_path`s of `descriptor.mod` with those of each other `.mod` \
               file in the mod's folder, a launcher file kept there to copy into the game's `mod` \
               folder, and reports each path that only one of them gives.",
        why: "The launcher reads the `.mod` file in the game's `mod` folder and Steam reads \
              `descriptor.mod`, so a path in only one makes the mod load different files, and \
              fail the multiplayer checksum, depending on how it was started.",
    },
    Rule {
        code: &["DescriptorVersionMismatch"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &[
                "descriptor.mod supported_version \"1.16.*\" does not match latest HOI4 1.17.3.",
            ],
            files: &[Source {
                path: "descriptor.mod",
                shown: true,
                text: "name=\"Example Mod\"\nsupported_version=\"1.16.*\"\n",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "descriptor",
        id: "descriptor_supported_version",
        notes: "Nothing is reported when no version can be found, say without a network. In CI, \
                cache the version with `actions/cache` (see \
                [`HEARTY_CACHE_DIR`](#HEARTY_CACHE_DIR)) so steamcmd only runs when the cache \
                is stale.",
        summary: "A `supported_version` in `descriptor.mod` that doesn't match the latest HOI4 \
                  release.",
        title: "Outdated supported_version",
        what: "Checks the version pattern of `descriptor.mod`'s `supported_version` (such as \
               `1.17.*`) against the latest release of Hearts of Iron IV, taken from the game's \
               Steam app info. hearty caches that for a day (see \
               [`HEARTY_CACHE_DIR`](#HEARTY_CACHE_DIR)), and otherwise asks steamcmd for it, \
               downloading steamcmd if it can't find it.",
        why: "The launcher warns players that a mod made for another version of the game may not \
              work, which puts them off a mod that works fine; an up-to-date \
              `supported_version` also tells them it's maintained.",
    },
    Rule {
        code: &["Misnamed"],
        examples: &[
            Example {
                args: &["--lint"],
                changes: None,
                diagnostics_only: true,
                expect: &["`is_at_war` isn't a trigger, so the game ignores it"],
                files: &[Source {
                    path: "common/scripted_triggers/example.txt",
                    shown: true,
                    text: "EXA_ready_for_war = {
	is_at_war = no
	stability > 0.5
}
",
                }],
                title: "",
            },
            Example {
                args: &["--fix"],
                changes: Some(&["2 misnamed triggers renamed"]),
                diagnostics_only: false,
                expect: &[],
                files: &[Source {
                    path: "common/scripted_triggers/example.txt",
                    shown: true,
                    text: "EXA_ready_for_war = {
	is_at_war = no
	stability > 0.5
}
",
                }],
                title: "",
            },
        ],
        fix: Some(true),
        group: "misread",
        id: "misnamed",
        notes: "Only blocks the game reads as triggers or runs as effects are checked (see \
                [where triggers and effects are](#group-misread)), so a variable named \
                `stability` in `check_variable` is fine, as is the effect `army_experience = 10`. \
                [`--fix`](#--fix) renames a trigger whose meaning is certain; the misnamed \
                iterators go through other states than the name says, so they are only \
                reported.",
        summary: "A trigger or effect under a name that isn't one, from a list of common \
                  mix-ups.",
        title: "Misnamed trigger or effect",
        what: "Reports these triggers and effects, which the game doesn't know, with the one \
               meant:

- triggers: `is_at_war` (`has_war`); `stability`, `war_support`, `political_power`, \
`manpower`, `army_experience`, `navy_experience`, `air_experience`, `legitimacy` and `fuel` \
(`has_stability` and so on); `has_command_power`, `has_threat` and `has_surrender_progress` \
(`command_power`, `threat`, `surrender_progress`); `any_owned_controlled_state` \
(`any_controlled_state`); `is_in_faction` given a country (`is_in_faction_with`);
- effects: `event_country`, `event_news` and `event_state` (`country_event` and so on); \
`every_owned_controlled_state` (`every_controlled_state`).",
        why: "The game ignores a trigger or effect it doesn't know, usually without a word in \
              `error.log`, so the block does less than it says.",
    },
    Rule {
        code: &["LimitInElse"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 else made an else_if"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_reward = {
	if = {
		limit = { has_war = yes }
		add_war_support = 0.05
	}
	else = {
		limit = { has_stability < 0.5 }
		add_stability = 0.05
	}
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "misread",
        id: "limit_in_else",
        notes: "[`--fix`](#--fix) makes the branch an `else_if`, which is what a `limit` there \
                means.",
        summary: "A `limit` in an `else`.",
        title: "limit in else",
        what: "Reports a `limit` in an `else` block, of effects or of triggers.",
        why: "An `else` runs when no branch before it did; it has no condition of its own. The \
              game logs an error for the `limit` rather than make the branch conditional.",
    },
    Rule {
        code: &["BareWord"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`EXA_is_ready` stands alone"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_reward = {
	if = {
		limit = { NOT = { EXA_is_ready } }
		add_political_power = 50
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "misread",
        id: "bare_word",
        notes: "Lists in the arguments of a trigger or effect (`add_ideas = { a b }`) are not \
                checked: only blocks the game reads as triggers or runs as effects are.",
        summary: "A lone word where a trigger or effect belongs.",
        title: "Lone word",
        what: "Reports a word with no `=` and no value in a block of triggers or effects, such \
               as `EXA_is_ready` for `EXA_is_ready = yes`, and a quoted string standing alone \
               there, which is usually what is left when a quote inside a quoted string ends it \
               early.",
        why: "A trigger or effect needs a value: the game skips a lone word.",
    },
    Rule {
        code: &["VariableComparison"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 comparison rewritten"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_has_enough_reserves = {
	check_variable = { EXA_reserves >= 5 }
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "misread",
        id: "variable_comparison",
        notes: "[`--fix`](#--fix) writes the long form when the `check_variable` holds just the \
                comparison.",
        summary: "`>=` or `<=` in the short form of `check_variable`.",
        title: "Variable comparison",
        what: "Reports `check_variable = { x >= 5 }` and `check_variable = { x <= 5 }`. The short \
               form takes `=`, `<` and `>`, as the game's documentation lists; for the others, \
               write the long form, `check_variable = { var = x value = 5 compare = \
               greater_than_or_equals }`.",
        why: "The short form never matches with `>=` or `<=`, so the trigger is never true.",
    },
    Rule {
        code: &["MathBesideValue"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`add` beside `value` isn't arithmetic"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_count_reserves = {
	set_variable = { var = EXA_reserves value = EXA_base add = 3 }
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "misread",
        id: "math_beside_value",
        notes: "",
        summary: "Arithmetic beside a variable effect's `value`, rather than in it.",
        title: "Arithmetic beside value",
        what: "Reports `add`, `subtract`, `multiply`, `divide`, `modulo`, `min` or `max` beside \
               the `value` of `set_variable` and the other effects that set or change a \
               variable. The arithmetic goes inside the value: `value = { value = EXA_base add \
               = 3 }`.",
        why: "The effect takes `var`, `value` and `tooltip`, and ignores the rest: the \
              arithmetic doesn't happen.",
    },
    Rule {
        code: &["FractionScale"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`has_stability` is a value from 0 to 1, so it is never 50"],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_is_stable = {
	has_stability > 50
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "misread",
        id: "fraction_scale",
        notes: "Only numbers written out are checked, not variables. The game's documentation \
                says `threat` is a value from 0 to 1 too, but vanilla compares it with \
                percentages as often, so it isn't checked.",
        summary: "`has_stability` or `has_war_support` compared with a percentage.",
        title: "Percentage for a fraction",
        what: "Reports `has_stability` and `has_war_support` compared with a number over 1. \
               Stability and war support go from 0 to 1 (0.5 is 50%).",
        why: "No stability is over 1, so `has_stability > 50` is never true, and \
              `has_stability < 50` always is.",
    },
    Rule {
        code: &["StatEffectMagnitude"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`add_stability` takes a fraction (0.05 is 5%), so 5 is 500%"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_reward = {
	add_stability = 5
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "misread",
        id: "stat_effect_magnitude",
        notes: "Only numbers written out are checked, not variables. Vanilla writes these \
                effects with fractions over 4,000 times, and with a percentage once.",
        summary: "`add_stability`, `add_war_support`, `set_stability` or `set_war_support` given \
                  a percentage.",
        title: "Percentage for a stat effect",
        what: "Reports `add_stability`, `add_war_support`, `set_stability` and \
               `set_war_support` given a number over 1, or under -1. They take fractions: \
               `add_stability = 0.05` adds 5%.",
        why: "`add_stability = 5` adds 500%, which the cap of 100% hides: the effect does far \
              more than the 5% meant.",
    },
    Rule {
        code: &["ClampBounds"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`clamp_variable` has a `min` of 10 above its `max` of 0"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_clamp_reserves = {
	clamp_variable = { var = EXA_reserves min = 10 max = 0 }
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "misread",
        id: "clamp_bounds",
        notes: "Only numbers written out are checked, not variables.",
        summary: "A `clamp_variable` whose `min` is above its `max`.",
        title: "Clamp bounds",
        what: "Reports `clamp_variable` and `clamp_temp_variable` whose `min` is a number above \
               its `max`.",
        why: "The game takes the larger of the variable and `min` after the smaller of it and \
              `max`, so the variable always ends up at `min`.",
    },
    Rule {
        code: &["EffectArgument"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`while_loop_effect` has no `max_iterations`"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_spend_reserves = {
	while_loop_effect = {
		limit = { check_variable = { EXA_reserves > 0 } }
		max_iterations = 10
		subtract_from_variable = { EXA_reserves = 1 }
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "misread",
        id: "effect_argument",
        notes: "",
        summary: "An argument an effect doesn't take, or of the wrong kind.",
        title: "Effect argument",
        what: "Reports `max_iterations` in a `while_loop_effect`, which has no such field (the \
               game stops every loop after 1,000 iterations), and a `random_select_amount` that \
               isn't a whole number.",
        why: "The effect ignores the argument, so it doesn't do what the argument says.",
    },
    Rule {
        code: &["OutOfOrder"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["this focus is placed relative to `EXA_national_plan`, which comes later"],
            files: &[
                Source {
                    path: "common/national_focus/example.txt",
                    shown: true,
                    text: "focus_tree = {
	id = EXA_focus_tree

	focus = {
		id = EXA_army_reform
		relative_position_id = EXA_national_plan
		x = -1
		y = 1
		cost = 10
	}

	focus = {
		id = EXA_national_plan
		x = 5
		y = 0
		cost = 10
	}
}
",
                },
                Source {
                    path: LOCALISATION,
                    shown: false,
                    text: "\u{feff}l_english:
 EXA_army_reform:0 \"Army Reform\"
 EXA_national_plan:0 \"National Plan\"
",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "out_of_order",
        notes: "[Focus sorting](#sort_focuses) puts each focus after the focus it is placed \
                relative to, so this is only left in a file `--format` can't sort.",
        summary: "A focus placed relative to a focus later in its file.",
        title: "Focus before its position",
        what: "Reports a focus whose `relative_position_id` names a focus that comes later in \
               the same file.",
        why: "The game places focuses in file order, so the later focus has no position yet: \
              in vanilla, no focus comes before the focus it is placed by.",
    },
    Rule {
        code: &["OverlappingFocuses"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`EXA_navy_reform` is drawn at (1, 1), one column from `EXA_army_reform`"],
            files: &[
                Source {
                    path: "common/national_focus/example.txt",
                    shown: true,
                    text: "focus_tree = {
	id = EXA_focus_tree

	focus = {
		id = EXA_national_plan
		x = 0
		y = 0
		cost = 10
	}

	focus = {
		id = EXA_army_reform
		prerequisite = { focus = EXA_national_plan }
		relative_position_id = EXA_national_plan
		x = 0
		y = 1
		cost = 10
	}

	focus = {
		id = EXA_navy_reform
		prerequisite = { focus = EXA_national_plan }
		relative_position_id = EXA_national_plan
		x = 1
		y = 1
		cost = 10
	}
}
",
                },
                Source {
                    path: LOCALISATION,
                    shown: false,
                    text: "\u{feff}l_english:
 EXA_national_plan:0 \"National Plan\"
 EXA_army_reform:0 \"Army Reform\"
 EXA_navy_reform:0 \"Navy Reform\"
",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "overlapping_focuses",
        notes: "A focus is at its `x` and `y`, counted from the focus its `relative_position_id` \
                names. Only positions the file settles count: not a focus with an `offset`, a \
                coordinate that isn't a whole number, or one placed by a focus of another file. \
                Each `focus_tree` is a grid of its own, and the shared focuses of a file share \
                one only with those joined to them by a prerequisite or a position. Two focuses \
                that may both be hidden by an `allow_branch` (their own or a prerequisite's) may \
                be alternatives drawn in one place, so they aren't reported.",
        summary: "Two focuses drawn over each other.",
        title: "Overlapping focuses",
        what: "Reports a focus in the same row as an earlier focus of its tree, at the same \
               column or the next one.",
        why: "A focus is drawn two columns wide, so the two cover each other, and one can't be \
              read or clicked.",
    },
    Rule {
        code: &["LineThroughFocus"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &[
                "the line from `EXA_national_plan` to `EXA_navy_reform` runs straight \
                 through `EXA_army_reform`",
            ],
            files: &[
                Source {
                    path: "common/national_focus/example.txt",
                    shown: true,
                    text: "focus_tree = {
	id = EXA_focus_tree

	focus = {
		id = EXA_national_plan
		x = 0
		y = 0
		cost = 10
	}

	focus = {
		id = EXA_army_reform
		prerequisite = { focus = EXA_national_plan }
		relative_position_id = EXA_national_plan
		x = 0
		y = 1
		cost = 10
	}

	focus = {
		id = EXA_navy_reform
		prerequisite = { focus = EXA_national_plan }
		relative_position_id = EXA_national_plan
		x = 0
		y = 2
		cost = 10
	}
}
",
                },
                Source {
                    path: LOCALISATION,
                    shown: false,
                    text: "\u{feff}l_english:
 EXA_national_plan:0 \"National Plan\"
 EXA_army_reform:0 \"Army Reform\"
 EXA_navy_reform:0 \"Navy Reform\"
",
                },
            ],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "line_through_focus",
        notes: "Only for a prerequisite in the same column as the focus requiring it, whose line \
                is drawn straight: where a line between two columns turns isn't checked. \
                Positions are settled as for [overlapping focuses](#overlapping_focuses), and a \
                focus that may be hidden by an `allow_branch` isn't reported against one that \
                may be hidden too.",
        summary: "A prerequisite's line drawn through a focus between the two it joins.",
        title: "Line through a focus",
        what: "Reports a prerequisite in the same column as the focus requiring it when another \
               focus sits in that column in a row between them.",
        why: "The line is drawn straight down the column, behind the focus between them, so it \
              looks as if that focus is the prerequisite.",
    },
    Rule {
        code: &["ContradictoryAnd"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`tag` can't be both `USA` and `CHI`"],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_is_pacific_power = {
	tag = USA
	tag = CHI
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "contradictory_and",
        notes: "Not in `OR`, `NOT` or `count_triggers`, and only for values written out: `tag = \
                ROOT` may be either.",
        summary: "Two values of a trigger with one value, where both must be true.",
        title: "Contradictory triggers",
        what: "Reports two different values of `tag`, `original_tag`, `has_government` or \
               `has_country_leader_ideology` in one block whose triggers must all be true. To \
               accept either, put them in an `OR`.",
        why: "A country has one tag and one government, so the block is never true.",
    },
    Rule {
        code: &["ShadowedBranch"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["this `else_if` never runs"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_reward = {
	if = {
		limit = { has_army_experience > 50 }
		add_political_power = 50
	}
	else_if = {
		limit = { has_army_experience > 100 }
		add_political_power = 100
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "shadowed_branch",
        notes: "A `limit` implies an earlier one when it holds each of that one's triggers, or \
                a comparison with a number strictly past the earlier one's (`> 100` past `> 50`). \
                Some triggers read `>` as `>=`, so an equal number isn't counted.",
        summary: "An `else_if` that never runs, because an earlier branch catches everything it \
                  would.",
        title: "Shadowed branch",
        what: "Reports an `else_if` whose `limit` is only true when the `limit` of a branch \
               before it in the same chain is too.",
        why: "The first branch whose `limit` is true runs, so the `else_if` never does. Usually \
              the branches are in the wrong order, or a `limit` was copied without changing it.",
    },
    Rule {
        code: &["TautologicalOr"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["this `OR` has both `is_ai = yes` and `is_ai = no`"],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_can_surrender = {
	OR = {
		is_ai = yes
		is_ai = no
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "tautological_or",
        notes: "",
        summary: "An `OR` that is always true.",
        title: "Always-true OR",
        what: "Reports an `OR` holding one trigger set both to `yes` and to `no`.",
        why: "One of the two is always true, so the `OR` is too: usually one of them was meant \
              to be another trigger.",
    },
    Rule {
        code: &["DuplicateCondition"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["this trigger is written twice in the same block"],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_has_city = {
	OR = {
		has_state_category = town
		has_state_category = city
		has_state_category = town
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "duplicate_condition",
        notes: "Triggers compare as the game reads them, whatever their spacing. Not in \
                `count_triggers`, where a trigger written twice counts twice, nor among \
                effects, which may run twice.",
        summary: "A trigger written twice in one block.",
        title: "Duplicate trigger",
        what: "Reports a trigger written twice in one block of triggers.",
        why: "The second changes nothing, and is usually a copy that was meant to be changed.",
    },
    Rule {
        code: &["SelfFiringEvent"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["event `example.1` fires itself from its `immediate` with no delay"],
            files: &[Source {
                path: "events/example.txt",
                shown: true,
                text: "add_namespace = example

country_event = {
	id = example.1
	hidden = yes
	is_triggered_only = yes

	immediate = {
		add_political_power = 1
		country_event = example.1
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "self_firing_event",
        notes: "Only fires in the event's `immediate` itself, or a `hidden_effect` in it, count: \
                a fire in an `if`, or from an option the player picks, may stop.",
        summary: "An event that fires itself, with no delay, every time it fires.",
        title: "Event firing itself",
        what: "Reports an event whose `immediate` fires the event itself with no `days`, \
               `hours`, `months` or `random_days`.",
        why: "Each firing fires it again at once, so it never stops and the game hangs.",
    },
    Rule {
        code: &["AllowedIsStatic"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`allowed` is checked once, when the game starts"],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_category = {
	EXA_raise_funds = {
		allowed = {
			tag = EXA
			has_war = yes
		}
		cost = 50
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "allowed_is_static",
        notes: "These triggers are reported: `check_variable`, `controls_state`, `date`, \
                `has_army_manpower`, `has_capitulated`, `has_completed_focus`, \
                `has_country_flag`, `has_global_flag`, `has_government`, `has_idea`, \
                `has_manpower`, `has_opinion`, `has_political_power`, `has_stability`, \
                `has_war`, `has_war_support`, `is_in_faction`, `is_puppet`, `is_subject`, \
                `num_of_civilian_factories`, `num_of_factories`, `num_of_military_factories` \
                and `owns_state`.",
        summary: "A decision's `allowed` checking what changes in play.",
        title: "Changing triggers in allowed",
        what: "Reports triggers in the `allowed` of a decision or decision category that check \
               what changes during a game, such as `has_war` or `has_completed_focus`. They \
               belong in `visible` or `available`.",
        why: "The game checks `allowed` once, when the game starts or a save loads, to know \
              whether a country has the decision at all, so it doesn't see the trigger change.",
    },
    Rule {
        code: &["DecisionFieldKind"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["`timeout_effect` is a field of a mission"],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_category = {
	EXA_raise_funds = {
		cost = 50
		complete_effect = { add_political_power = 100 }
		timeout_effect = { add_stability = -0.05 }
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "decision_field_kind",
        notes: "",
        summary: "A field that does nothing in the kind of decision it is in.",
        title: "Field of another kind of decision",
        what: "Reports a mission's fields (`timeout_effect`, `activation`, \
               `selectable_mission = yes`) in a decision with no `days_mission_timeout`, and \
               `cancel_if_not_visible = yes` in a decision with no `visible`.",
        why: "The game ignores a mission's fields in a decision that isn't a mission, and a \
              decision with no `visible` is always visible, so neither does anything.",
    },
    Rule {
        code: &["ConstructionProvince"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 province selector fixed"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_build_bunker = {
	add_building_construction = {
		type = bunker
		level = 1
		province = { province = 3529 }
	}
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "logic",
        id: "construction_province",
        notes: "",
        summary: "A province in the `province` block of `add_building_construction` given as \
                  `province`.",
        title: "Construction province",
        what: "Reports `province = 1234` inside the `province = { .. }` block of \
               `add_building_construction`. The block selects provinces with `id`, \
               `all_provinces` and `limit_to_*`; a province alone is written `province = 1234` \
               without the block.",
        why: "The block doesn't read `province`, so nothing is built.",
    },
    Rule {
        code: &["TooltipHidesHidden"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 hidden_trigger unwrapped"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_can_reform = {
	custom_trigger_tooltip = {
		tooltip = EXA_can_reform_tt
		hidden_trigger = {
			has_war = no
		}
	}
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "logic",
        id: "tooltip_hides_hidden",
        notes: "",
        summary: "A `hidden_trigger` directly inside `custom_trigger_tooltip`.",
        title: "hidden_trigger in custom_trigger_tooltip",
        what: "Reports a `hidden_trigger` that is a direct child of a `custom_trigger_tooltip`. \
               [`--fix`](#--fix) unwraps its triggers.",
        why: "`custom_trigger_tooltip` shows its `tooltip` in place of its triggers, so they are \
              hidden already.",
    },
    Rule {
        code: &["NoopEffect"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["this `swap_ideas` removes `EXA_reserves_1` and adds it back"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_upgrade_reserves = {
	swap_ideas = {
		remove_idea = EXA_reserves_1
		add_idea = EXA_reserves_1
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "logic",
        id: "noop_effect",
        notes: "",
        summary: "An effect that undoes itself.",
        title: "Effect that does nothing",
        what: "Reports a `swap_ideas` whose `remove_idea` and `add_idea` are the same idea.",
        why: "It removes the idea and adds it back, which does nothing; usually the idea added \
              was meant to be the next one.",
    },
    Rule {
        code: &["SingleConditionOr"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 single-condition OR unwrapped"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_can_reform = {
	OR = {
		has_war = no
	}
	has_stability > 0.5
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "simplify",
        id: "single_condition_or",
        notes: "An `OR` with a comment inside is reported but not unwrapped.",
        summary: "An `OR` holding one trigger.",
        title: "OR of one trigger",
        what: "Reports an `OR` with exactly one trigger in it. [`--fix`](#--fix) unwraps it, \
               taking a level of indentation off its lines.",
        why: "An `OR` of one trigger is just that trigger, one level deeper.",
    },
    Rule {
        code: &["RedundantAnd"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 redundant AND unwrapped"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_can_reform = {
	AND = {
		has_war = no
		has_stability > 0.5
	}
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "simplify",
        id: "redundant_and",
        notes: "An `AND` directly in `OR`, `NOT` or `count_triggers` groups its triggers into \
                one, and isn't reported.",
        summary: "An `AND` where triggers are AND-ed already.",
        title: "Redundant AND",
        what: "Reports an `AND` in a block whose triggers must all be true anyway: a trigger \
               block, `limit`, a scope, an iterator or another `AND`. [`--fix`](#--fix) unwraps \
               it.",
        why: "Its triggers mean the same without it, one level less deep.",
    },
    Rule {
        code: &["ShortForm"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["2 blocks shortened"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_start_crisis = {
	set_country_flag = { flag = EXA_crisis }
	country_event = { id = example.1 }
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "simplify",
        id: "short_form",
        notes: "Only a block holding nothing else is reported: `country_event = { id = \
                example.1 days = 3 }` needs its block.",
        summary: "An event fire or flag written as a block holding just its name.",
        title: "Long form",
        what: "Reports `country_event = { id = example.1 }` (and the other event types), \
               `set_country_flag = { flag = x }`, `has_country_flag = { flag = x }` and \
               `clr_country_flag = { flag = x }` (and their state, global and character forms) \
               when the block holds nothing else. [`--fix`](#--fix) writes the short form, \
               `country_event = example.1`.",
        why: "The short form says the same in less.",
    },
    Rule {
        code: &["ExistsScope"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 existence check shortened"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_triggers/example.txt",
                shown: true,
                text: "EXA_rival_exists = {
	GER = { exists = yes }
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "simplify",
        id: "exists_scope",
        notes: "",
        summary: "`GER = { exists = yes }` for `country_exists = GER`.",
        title: "Existence check",
        what: "Reports a country's scope holding only `exists = yes`. [`--fix`](#--fix) writes \
               `country_exists` for it.",
        why: "`country_exists = GER` says the same without opening a scope.",
    },
    Rule {
        code: &["RedundantThis"],
        examples: &[Example {
            args: &["--fix"],
            changes: Some(&["1 THIS block unwrapped"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_reward = {
	THIS = {
		add_political_power = 50
	}
}
",
            }],
            title: "",
        }],
        fix: Some(true),
        group: "simplify",
        id: "redundant_this",
        notes: "Directly in `OR`, `NOT` or `count_triggers`, a `THIS` block groups its triggers \
                into one, so [`--fix`](#--fix) makes it an `AND` there rather than unwrap it. A \
                `THIS` block reading `PREV` isn't reported, since `PREV` in it is the scope it \
                is in.",
        summary: "A `THIS` block, which opens the scope it is in.",
        title: "THIS block",
        what: "Reports a `THIS = { .. }` block of triggers or effects. [`--fix`](#--fix) \
               unwraps it.",
        why: "`THIS` is the scope the block is in already, so it adds a level for nothing.",
    },
    Rule {
        code: &["MergeableScopes"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["this `GER` block follows another, so the two can be one"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_reward_germany = {
	GER = { add_political_power = 50 }
	GER = { add_stability = 0.05 }
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "simplify",
        id: "mergeable_scopes",
        notes: "Only country tags and `ROOT`, `FROM` and `THIS` (and chains of them) count, \
                since what a scope such as `capital_scope` or `event_target:x` names may change \
                between the blocks. Not in `OR`, `NOT`, `count_triggers` or `random_list`.",
        summary: "Two blocks of one scope in a row.",
        title: "Adjacent scopes",
        what: "Reports a block of a scope that follows a block of the same scope, such as two \
               `GER = { .. }` blocks in a row.",
        why: "One block says the same, and shows its scope once in the tooltip rather than \
              twice.",
    },
    Rule {
        code: &["RandomListToRandom"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["write `random = { chance = 30 ... }`"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_maybe_reward = {
	random_list = {
		30 = { add_political_power = 50 }
		70 = { }
	}
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "simplify",
        id: "random_list_to_random",
        notes: "Not when a bucket has a `modifier`, which `random` doesn't take.",
        summary: "A `random_list` that runs its effects or nothing.",
        title: "random_list for random",
        what: "Reports a `random_list` of two buckets, one of them empty, and gives the \
               `chance` of the `random` that says the same.",
        why: "`random = { chance = 30 .. }` says it more simply.",
    },
    Rule {
        code: &["RepeatedCreateUnit"],
        examples: &[Example {
            args: &["--lint"],
            changes: None,
            diagnostics_only: true,
            expect: &["these 2 `create_unit` blocks are the same"],
            files: &[Source {
                path: "common/scripted_effects/example.txt",
                shown: true,
                text: "EXA_raise_militia = {
	create_unit = { division = \"division_template = Militia\" owner = EXA }
	create_unit = { division = \"division_template = Militia\" owner = EXA }
}
",
            }],
            title: "",
        }],
        fix: Some(false),
        group: "simplify",
        id: "repeated_create_unit",
        notes: "",
        summary: "Identical `create_unit` blocks in a row.",
        title: "Repeated create_unit",
        what: "Reports a run of identical `create_unit` blocks with no `count`.",
        why: "One block with `count = 2` says the same.",
    },
    Rule {
        code: &["FocusesReordered"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["3 focuses moved"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/national_focus/example.txt",
                shown: true,
                text: "focus_tree = {
	id = EXA_focus_tree

	# Needs the national plan, so it goes after it.
	focus = {
		id = EXA_army_reform
		prerequisite = { focus = EXA_national_plan }
		x = -1
		y = 1
		relative_position_id = EXA_national_plan
		cost = 10
	}

	focus = {
		id = EXA_naval_reform
		prerequisite = { focus = EXA_national_plan }
		x = 1
		y = 1
		relative_position_id = EXA_national_plan
		cost = 10
	}

	focus = {
		id = EXA_national_plan
		x = 5
		y = 0
		cost = 10
	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "sorting",
        id: "sort_focuses",
        notes: "A focus tree is left as it is if a focus that would move doesn't start its own \
                line (it follows the tree's `{` or another block on its line), and a whole file \
                if it doesn't parse, if two focuses of a tree share an `id`, or if the focuses \
                depend on each other in a cycle.",
        summary: "Sorts each focus tree so every focus comes after the focuses it depends on.",
        title: "Focus sorting",
        what: "Sorts the `focus` blocks of each top-level `focus_tree` in \
               `common/national_focus/*.txt` so that each comes after the focus it's positioned \
               relative to (`relative_position_id`) and after its `prerequisite`s. Otherwise \
               focuses keep their order: the sort is stable, so sorting sorted focuses changes \
               nothing.

A focus moves as a whole: its lines, the comment lines right above it and a comment after its \
closing brace. Anything else after its closing brace on its line (another entry, or the `}` \
closing the tree) stays where it is, on a line of its own. Between two focuses that move, a gap \
of blank lines becomes exactly one (see [blank lines](#blank_line_separators)).",
        why: "The tree then reads in the order its focuses are taken, and each focus's position \
              refers to a focus already read.",
    },
    Rule {
        code: &["EventsReordered"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["2 events moved"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "events/example.txt",
                shown: true,
                text: "add_namespace = example

country_event = {
	id = example.2
	title = example.2.t
	is_triggered_only = yes
	option = { name = example.2.a }
}

country_event = {
	id = example.10
	title = example.10.t
	is_triggered_only = yes
	option = { name = example.10.a }
}

country_event = {
	id = example.1
	title = example.1.t
	is_triggered_only = yes
	option = {
		name = example.1.a
		country_event = example.10
	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "sorting",
        id: "sort_events",
        notes: "An event file is left as it is if an event that would move doesn't start its own \
                line, if it doesn't parse, if two of its events share an `id`, or if its events \
                fire each other in a cycle.",
        summary: "Sorts an event file's events so each chain of events stays together, in \
                  natural order of their ids.",
        title: "Event sorting",
        what: "Sorts the top-level events (`country_event`, `news_event`, ...) of each \
               `events/*.txt` file into groups of events connected by the events they fire \
               (`country_event = example.10`, or `country_event = { id = example.10 }`, \
               anywhere in an event). Groups come in natural order of their earliest event id \
               (`example.2` before `example.10`), and so do the events of a group, each after \
               the events that fire it. The sort is stable, so sorting sorted events changes \
               nothing.

An event moves as a whole, like a focus (see [focus sorting](#sort_focuses)), and between two \
events that move a gap of blank lines becomes exactly one.",
        why: "A chain of events reads top to bottom in the order it fires, and an event is found \
              where its id says it is.",
    },
    Rule {
        code: &["SeparatorsNormalised"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["1 blank-line fix"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "events/example.txt",
                shown: true,
                text: "add_namespace = example

country_event = {
	id = example.1
	title = example.1.t
	option = { name = example.1.a }
}
country_event = {
	id = example.2
	title = example.2.t
	option = { name = example.2.a }
}



country_event = {
	id = example.3
	title = example.3.t
	option = { name = example.3.a }
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "spacing",
        id: "blank_line_separators",
        notes: "Only blank lines change: a comment or another entry between two definitions stays \
                where it is, and a block whose entries share lines is left alone. A focus or \
                event file counts one blank-line fix when its separators change but nothing \
                moves; when focuses or events move, the moves are counted instead. In decision \
                and technology files each gap changed counts one.",
        summary: "Exactly one blank line between the focuses of a tree, the events of a file, the \
                  decisions of a category and the technologies of a file.",
        title: "Blank lines between definitions",
        what: "The gap of blank lines between two definitions becomes exactly one blank line: \
               none become one, and several become one. This applies between the focuses of a \
               tree and the events of a file, wherever [focus sorting](#sort_focuses) and [event \
               sorting](#sort_events) apply, whether or not anything moves; and between the \
               decisions of a category and the technologies of a file.",
        why: "Each definition stands apart the same way, as in vanilla, and sorting never leaves \
              blocks run together or far apart.",
    },
    Rule {
        code: &["FieldsReordered"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["1 block with reordered fields"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
	EXA_build_factory = {
		complete_effect = {
			add_offsite_building = { type = industrial_complex level = 1 }
		}
		# Only in peacetime.
		available = { has_war = no }
		cost = 50
		icon = generic_industry
		ai_will_do = { base = 5 }
	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "field_order",
        id: "field_order",
        notes: "A block whose fields share a line with each other or with its braces is left as \
                it is; the definition blocks nested in it are still sorted.",
        summary: "Puts the fields of focuses, decisions, events, ideas, characters and \
                  technologies in vanilla's order.",
        title: "Field order",
        what: "Sorts the fields of each definition block into the order of its kind, listed \
               below. The orders were mined from vanilla HOI4 and three large mods, with \
               contested pairs settled by a reading order: identity, position, cost, \
               prerequisites, gates, modifiers, AI, effects.

Only the listed fields move, and only among the places listed fields already hold: fields hearty \
doesn't know and bare values keep their places, and repeated fields (several `option` or \
`prerequisite` fields) keep their order among themselves. A field moves as a whole, with the \
comment lines right above it and a comment after it on its line; blank lines, and comments set \
apart from fields by them, stay where they are.",
        why: "Every block of a kind reads the same way: what it is, where it sits, what it costs, \
              when it's allowed, what it does. A missing or out-of-place field stands out, and \
              diffs are about what changed.",
    },
    Rule {
        code: &["BlocksJoined"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["5 blocks joined onto one line"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/national_focus/example.txt",
                shown: true,
                text: "focus_tree = {
	id = EXA_focus_tree
	continuous_focus_position = {
		x = 50
		y = 1200
	}

	focus = {
		id = EXA_army_reform
		prerequisite = {
			focus = EXA_national_plan
		}
		mutually_exclusive = {
			focus = EXA_naval_reform
		}
		x = 4
		y = 1
		cost = 10
		available = {
			has_war = no
			has_government = democratic
		}
		bypass = {
			NOT = {
				has_government = democratic
			}
		}
		search_filters = {
			FOCUS_FILTER_ARMY_XP
			FOCUS_FILTER_MANPOWER
		}
		completion_reward = {
			# Pays for the reforms.
			add_political_power = 120
		}
	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "blocks",
        id: "join_short_blocks",
        notes: "Blocks with more than one `key = value` entry (but a position), a comment or a \
                multi-line string stay as they are, and so do empty blocks, which vanilla mostly \
                writes over two lines. When a chain doesn't fit, its inner blocks may still be \
                joined. Joining is one-way: a block already on one line is never split, however \
                long.",
        summary: "Joins a block holding one `key = value`, a list of values, a position, or a \
                  chain of such blocks onto one line when it fits.",
        title: "Joining short blocks",
        what: "Joins a block written over several lines onto one line, as `key = { focus = \
               EXA_national_plan }`, when it holds one of:\n\n- exactly one `key = value` entry, \
               or another comparison, such as `has_political_power > 100`;\n- only bare \
               values;\n- just an `x = ..` and a `y = ..`: a position, as \
               `continuous_focus_position = { x = 50 y = 1200 }`;\n- exactly one entry whose \
               block could be joined so itself, making a chain: `bypass = { NOT = { \
               has_government = democratic } }`.\n\nThe block mustn't hold a comment, be a \
               definition block (a focus, decision, event, ...) or hold one, and the line it \
               makes must fit in [`--max-width`](#--max-width) columns, a tab counting as \
               {{tab_width}}.",
        why: "`prerequisite = { focus = EXA_national_plan }` says in one line what took three, \
              as vanilla writes it, so files are shorter and quicker to scan.",
    },
    Rule {
        code: &["DefinitionsSplit"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["1 definition split over lines"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/ideas/example.txt",
                shown: true,
                text: "ideas = {
	country = {
		EXA_militia = { picture = generic_infantry modifier = { stability_factor = 0.05 } }
	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "blocks",
        id: "split_definitions",
        notes: "A definition's smaller parts, which vanilla writes on one line, stay as they \
                are: an event's block `desc`, a focus's `offset`, a focus tree's `shortcut` and \
                `inlay_window`, and a technology's `folder` and `path`. So does a definition \
                with one field.",
        summary: "Puts each field of a definition written on one line on a line of its own.",
        title: "Splitting definitions",
        what: "A definition block (an idea, a technology, a decision, an event, a focus, a \
               character, ...) written on one line with two or more fields is split, each field \
               on a line of its own one tab further in than the definition, and its `}` on a \
               line of its own. The fields are copied as they are, so a short block inside one \
               stays on one line.",
        why: "A definition is something a reader looks up, and its fields are what they look \
              for: vanilla writes every one over several lines. [Joining short \
              blocks](#join_short_blocks) never joins a definition, so the two rules never \
              undo each other.",
    },
    Rule {
        code: &["SpacingFixed"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["6 spacing fixes"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
	EXA_build_factory = {
		icon=generic_industry
		available = {has_war = no}
		cost   =   50	 	fire_only_once = yes
		modifier = {  political_power_gain=0.1  }
		ai_will_do = {
			base = 5
			modifier = { factor=0 has_political_power<100 }
		}
	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "spacing",
        id: "normalise_spacing",
        notes: "A gap holding a line break or a comment is left alone, so comments lined up after \
                entries stay lined up, and quoted strings are copied as they are.",
        summary: "One space around operators, between entries on a line, and inside the braces \
                  of one-line blocks.",
        title: "Spacing",
        what: "Puts exactly one space between a key and its operator, an operator and its value, \
               a key and the `{` of a block with no operator, a tag and its `{` (`rgb { .. }`), \
               two entries on one line, and a brace and an entry on its line, where the gap \
               holds only spaces and tabs. Every block on one line is rewritten in the same \
               form: `{ }` when empty, else `{ `, its entries separated by single spaces, and ` \
               }`.",
        why: "`x=-1`, `x = -1` and `x =  -1` mean the same: writing it one way keeps files \
              consistent, and diffs about what changed.",
    },
    Rule {
        code: &["LinesIndented"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["6 lines re-indented"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
    EXA_build_factory = {
        icon = generic_industry
      available = { has_war = no }
		cost = 50
    # Pays for itself
    #   in a year.
		modifier = { political_power_gain = 0.1 }
    }
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "spacing",
        id: "indent",
        notes: "Lines inside a quoted string that spans lines keep their indentation, which is \
                part of the text. Blank lines are left to [blank lines](#blank_lines) and \
                [trailing whitespace](#trailing_whitespace).",
        summary: "Indents each line with one tab per block it is in.",
        title: "Indentation",
        what: "Indents each line with one tab for each block it is inside. A line starting with \
               `}` sits one level out, however many `}` follow it, and a line opening two blocks \
               (`if = { limit = {`) counts both for the lines after it. A run of comment lines \
               moves as one: its least indented line goes to the depth, and the others keep how \
               much further in they are, as tabs and then spaces, so a banner or commented-out \
               code keeps its shape.",
        why: "Indentation is how a reader sees which block a line is in. Where it disagrees \
              with the braces, as it does on thousands of vanilla's lines, the file looks like \
              one thing and the game reads another. Tabs are what vanilla indents with.",
    },
    Rule {
        code: &["BlankLinesRemoved"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["3 blank lines removed"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {

	EXA_build_factory = {
		icon = generic_industry


		available = { has_war = no }
		cost = 50

	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "spacing",
        id: "blank_lines",
        notes: "A blank line after a `{` followed by a comment on its line stays, as do the blank \
                lines inside a quoted string. Blank lines at the end of a file are [the final \
                line break](#final_newline)'s.",
        summary: "No more than one blank line in a row, and none just inside a block's braces.",
        title: "Blank lines",
        what: "Removes the blank lines that separate nothing: all but one of two or more in a \
               row, those at the start of the file, those just after a `{` that ends its line, \
               and those just before a `}` that starts its line.",
        why: "One blank line is enough to set things apart. More, or one just inside a block, \
              spreads the file out without saying anything.",
    },
    Rule {
        code: &["TrailingWhitespace"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["2 lines with trailing whitespace trimmed"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
	EXA_build_factory = {
		icon = generic_industry  \x20
		cost = 50\t
	}
}
",
            }],
            title: "",
        }],
        fix: None,
        group: "spacing",
        id: "trailing_whitespace",
        notes: "Spaces at the end of a line inside a quoted string that spans lines are part of \
                the text, and stay. Localisation files are trimmed too, but the lines that \
                [Broken localisation line](#loc_line) reports.",
        summary: "Removes the spaces and tabs at the ends of lines.",
        title: "Trailing whitespace",
        what: "Removes the spaces and tabs that end a line.",
        why: "They can't be seen, so they change only by accident, and each such change is a \
              line in a diff that says nothing.",
    },
    Rule {
        code: &["LineEndingsFixed"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["2 line endings made consistent"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
	EXA_build_factory = {\r
		icon = generic_industry\r
		cost = 50
	}
}
",
            }],
            title: "The file ends two of its lines with `CR LF`, and the others with `LF`.",
        }],
        fix: None,
        group: "spacing",
        id: "line_endings",
        notes: "A file whose lines all end the same way is left alone, whichever way that is: git \
                checks files out with `CR LF` on Windows and `LF` elsewhere, and either is \
                fine. Localisation files get the same.",
        summary: "Gives a file's lines one kind of line ending.",
        title: "Line endings",
        what: "In a file whose lines end with both `LF` and `CR LF`, every line gets the kind \
               most of them already have (`LF` when it's a tie).",
        why: "A file mixing the two is an editor's accident. Editors show it as it is, \
              some with stray `^M` marks, and the lines that differ show up in diffs.",
    },
    Rule {
        code: &["FinalNewline"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["1 final line break fixed"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
	EXA_build_factory = {
		icon = generic_industry
		cost = 50
	}
}",
            }],
            title: "",
        }],
        fix: None,
        group: "spacing",
        id: "final_newline",
        notes: "A file of nothing but blank lines is left empty (a localisation file keeps its \
                byte order mark). Localisation files get the same.",
        summary: "Ends each file with exactly one line break.",
        title: "Final line break",
        what: "Ends each file with exactly one line break: one is added where the last line has \
               none, and blank lines after the last line are removed.",
        why: "Text files end with a line break by convention, and tools that join or compare \
              files expect it: without one, the next edit to the last line also shows a change \
              to the line break.",
    },
    Rule {
        code: &["CommentsReflowed"],
        examples: &[
            Example {
                args: &["--format"],
                changes: Some(&["3 comments reflowed"]),
                diagnostics_only: false,
                expect: &[],
                files: &[Source {
                    path: "common/decisions/example.txt",
                    shown: true,
                    text: "# The example decisions. Each costs political power, and the AI weighs them by how much it has to spare, so a
# country at peace takes them sooner.
EXA_decisions = {
	EXA_build_factory = {
		# Builds a civilian factory in the capital. Not available at war, when the factories are needed for the front.
		icon = generic_industry
		available = { has_war = no }
		cost = 50
		# Notes:
		# - The cost goes up by 25 each time the decision is taken, so taking it early is cheaper than waiting for war.
		# - The AI only takes it with political power to spare.
		complete_effect = {
			add_offsite_building = { type = industrial_complex level = 1 }
		}
	}
}
",
                }],
                title: "Prose wider than `--max-width` is rewrapped",
            },
            Example {
                args: &["--format"],
                changes: Some(&[]),
                diagnostics_only: false,
                expect: &[],
                files: &[Source {
                    path: "common/decisions/example.txt",
                    shown: true,
                    text: "##################################################################################################################
# Commented-out script, decorations and tables are left as they are, however wide.
##################################################################################################################
EXA_decisions = {
	EXA_build_factory = {
		icon = generic_industry
		#complete_effect = { add_offsite_building = { type = industrial_complex level = 1 } add_political_power = -50 }
		# Level    Cost    Factories    When                                                                    Notes
		# 1        50      1            peace                                                                   cheap
		# Lines that fit are never joined,
		# even when they would fit on one line.
		cost = 50
	}
}
",
                }],
                title: "Everything else is left as it is",
            },
        ],
        fix: None,
        group: "comments",
        id: "reflow_comments",
        notes: "Paragraphs whose indentation and `#` marks leave fewer than {{min_text_columns}} \
                columns for text are left alone, as are comments after code on their line \
                (`x = y # why`). Running the rule on its own output changes nothing.",
        summary: "Rewraps comments of prose with a line wider than `--max-width`.",
        title: "Comment reflow",
        what: "Rewraps each paragraph of prose in full-line comments that has a line wider than \
               [`--max-width`](#--max-width) columns (a tab counting as {{tab_width}}). From the \
               paragraph's first line that is too wide to its end, the words are refilled \
               greedily, each line taking as many as fit after the paragraph's indentation and \
               `#` marks. Only the spaces and line breaks between words change: every word is kept, \
               in order, and new lines end like the lines they replace (CRLF stays CRLF).

A line is prose unless it is commented-out script or data (`#has_war = yes`, `# NOT = {`, a lone \
token such as `# GER_focus_x`, a line inside a commented-out block), a decoration (`# ----`, \
`### Focus tree ###`, or more than {{max_marker}} `#` marks), text lined up in columns (a tab, or two \
spaces in a row mid-sentence), or empty. Such lines are never changed, and end a paragraph.

A paragraph is a run of prose lines with the same indentation and `#` marks, their text starting in \
the same column, each carrying on the text of the line above. HOI4 comments are as often a stack \
of one-line notes as wrapped prose, so a line starts a note of its own when it begins with a \
label (`TODO:`, `Note:`) or the line above ends a sentence; and where that's in doubt (a line \
starting with a capital letter or a token of script after an unfinished sentence, a line whose \
first word would have fitted on the line above, or lines wider than {{unwrapped_width}} \
columns, or than [`--max-width`](#--max-width) plus {{unwrapped_margin}} if that is more, which \
nobody wraps by hand) the paragraphs are left as they are. List items (`- `, \
`* `, `+ `, `• `, or a number of up to {{max_item_digits}} digits and `. ` or `) `) start \
paragraphs of their own, their lines hanging under the item's text.

A paragraph with no line too wide is never touched: lines that fit are never joined, and a line \
wider only for holding a single word, such as a URL, is no reason to rewrap.",
        why: "Long comment lines run off the side of editors and diffs, and rewrapping them by hand \
              after every edit is tedious.",
    },
    Rule {
        code: &["ByteOrderMark"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["1 byte order mark fixed"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "l_english:
 example.1.t:0 \"The Example Crisis\"
",
            }],
            title: "The file starts without a byte order mark.",
        }],
        fix: None,
        group: "localisation_files",
        id: "byte_order_mark",
        notes: "An empty file is left empty.",
        summary: "Starts each localisation file with exactly one byte order mark.",
        title: "Byte order mark",
        what: "Starts each localisation file with exactly one UTF-8 byte order mark: one is added \
               where there is none, and any more are removed.",
        why: "The game reads a localisation file only if it starts with a byte order mark, and \
              many editors drop the mark when they save.",
    },
    Rule {
        code: &["LocalisationLaidOut"],
        examples: &[Example {
            args: &["--format"],
            changes: Some(&["3 localisation lines laid out"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: LOCALISATION,
                shown: true,
                text: "\u{feff}l_english:
# The crisis
\texample.1.t:0 \"The Example Crisis\"
   example.1.d:0\"Something has happened.\"
",
            }],
            title: "",
        }],
        fix: None,
        group: "localisation_files",
        id: "loc_layout",
        notes: "A line that [Broken localisation line](#loc_line) reports is left as it is, \
                as are the comments before the header. The version number after a key's colon \
                is kept, or its absence.",
        summary: "Indents a localisation file's lines by one space, with one space before each \
                  value.",
        title: "Localisation layout",
        what: "Writes the header of each localisation file without indentation, indents every \
               line after it, keys and comments alike, by one space, and puts one space between \
               each `key:0` and its value.",
        why: "It is the layout of the base game's files. Any other works in the game, but a file \
              mixing tabs and spaces, or keys run into their values, is harder to read and to \
              diff.",
    },
];

/// More about some options than `--help` says, by option id.
const OPTION_DETAILS: &[(&str, &str)] = &[
    (
        "check",
        "Runs the formatter without writing, prints what it would change, and exits with an \
         error if any file would change: use it in CI.",
    ),
    (
        "fix",
        "Removes [redundant fields](#group-redundant), except those whose removal would delete \
         a comment, and prints what it changed.",
    ),
    (
        "flamegraph",
        "Open the SVG in a browser: hover over a frame for its time, click to zoom. It works \
         with any actions, and doesn't change what they do.",
    ),
    (
        "format",
        "Applies every [formatting rule](#formatting) to the `*.txt` files under `common/`, \
         `events/` and `history/`, and prints what it changed.",
    ),
    (
        "lint",
        "Reports [missing localisation](#missing_localisation), \
         [`descriptor.mod` problems](#group-descriptor) and \
         [redundant fields](#group-redundant), and exits with an error if it finds missing \
         localisation or redundant fields: `descriptor.mod` problems are only warnings. It \
         needs a `descriptor.mod` in the mod's folder.",
    ),
    (
        "timings",
        "`active` is the time threads spent in a part and the parts under it, summed over \
         threads; `self` is the part of it not spent in a part nested in it; `share` is its \
         share of the total, parts under 0.5% being folded into a `… N more` line.",
    ),
];

/// Examples of some options, by option id.
const OPTION_EXAMPLES: &[(&str, &[Example])] = &[
    (
        "check",
        &[Example {
            args: &["--check"],
            changes: Some(&["2 spacing fixes"]),
            diagnostics_only: false,
            expect: &["formatting check failed"],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
	EXA_build_factory = {
		icon=generic_industry
		cost   =   50
	}
}
",
            }],
            title: "",
        }],
    ),
    (
        "fix",
        &[Example {
            args: &["--fix"],
            changes: Some(&["1 redundant field removed"]),
            diagnostics_only: false,
            expect: &[],
            files: &[Source {
                path: "common/decisions/example.txt",
                shown: true,
                text: "EXA_decisions = {
	EXA_build_factory = {
		icon = generic_industry
		cost = 50
		fire_only_once = no
	}
}
",
            }],
            title: "",
        }],
    ),
    (
        "max_width",
        &[
            Example {
                args: &["--format"],
                changes: Some(&["1 block joined onto one line"]),
                diagnostics_only: false,
                expect: &[],
                files: MAX_WIDTH_EXAMPLE,
                title: "`--max-width 100` (the default)",
            },
            Example {
                args: &["--format", "--max-width", "60"],
                changes: Some(&["1 comment reflowed"]),
                diagnostics_only: false,
                expect: &[],
                files: MAX_WIDTH_EXAMPLE,
                title: "`--max-width 60`",
            },
        ],
    ),
];

/// What the `--max-width` examples format.
const MAX_WIDTH_EXAMPLE: &[Source] = &[Source {
    path: "common/decisions/example.txt",
    shown: true,
    text: "EXA_decisions = {
	EXA_build_factory = {
		# Builds a civilian factory in the capital, if there is room for one.
		icon = generic_industry
		available = {
			has_completed_focus = EXA_industrial_expansion_program
		}
		complete_effect = {
			add_offsite_building = { type = industrial_complex level = 1 }
		}
	}
}
",
}];

/// What the environment variables hearty reads do, by name.
const ENVIRONMENT: &[(&str, &str)] = &[
    (
        "CLICOLOR_FORCE",
        "Set to anything but `0` to print in colour even when the output isn't a terminal, such \
         as in a CI log.",
    ),
    (
        "HEARTY_CACHE_DIR",
        "Where the lint caches the latest HOI4 version, for a day, and keeps the steamcmd it \
         downloads. In GitHub Actions, cache it with `actions/cache` so steamcmd only runs when \
         the cache is stale.",
    ),
    (
        "HEARTY_GAME_DIR",
        "Hearts of Iron IV's folder, whose localisation counts as the mod's, when \
         [`--game-dir`](#--game-dir) isn't given. Set it to an empty value to leave the base \
         game out.",
    ),
    (
        "NO_COLOR",
        "Set to anything but an empty value to print without colour.",
    ),
];

/// A mod's file for an example to run hearty on.
#[derive(Debug, Clone, Copy)]
struct Source {
    /// Relative to the mod's folder, with `/`.
    path: &'static str,
    /// Whether the site shows the file (a localisation file that only keeps
    /// an example free of missing keys need not be).
    shown: bool,
    text: &'static str,
}

/// An example of a rule or an option: hearty run on a mod of its own.
#[derive(Debug)]
struct Example {
    /// The arguments after `hearty`, run in the mod's folder.
    args: &'static [&'static str],
    /// The changes the summary of `--format`, `--check` or `--fix` must
    /// list (its `Changes:` line), none meaning that nothing changed; `None`
    /// for a lint.
    changes: Option<&'static [&'static str]>,
    /// Whether to show just the diagnostics (stderr, but its closing error)
    /// rather than all the output.
    diagnostics_only: bool,
    /// Text the output must hold, ANSI escapes stripped.
    expect: &'static [&'static str],
    files: &'static [Source],
    /// A caption, in the site's Markdown; none if empty.
    title: &'static str,
}

/// A group of rules on the site.
#[derive(Debug)]
struct Group {
    /// `lint` or `format`.
    category: &'static str,
    id: &'static str,
    /// Prose above the group's rules, in the site's Markdown.
    intro: &'static str,
    name: &'static str,
}

/// A rule described here. Its prose is the site's Markdown (see `docs/app.js`:
/// paragraphs, `- ` lists, `code`, **bold** and `[links](#id)`), where
/// `{{name}}` stands for the constant `name` of `hearty --rules-json`.
#[derive(Debug)]
struct Rule {
    /// The diagnostics or kinds of change (`src/report.rs`'s `Change`) in the
    /// code that the rule describes.
    code: &'static [&'static str],
    examples: &'static [Example],
    /// For a lint, whether `--fix` fixes it.
    fix: Option<bool>,
    group: &'static str,
    id: &'static str,
    /// Limits and fine print.
    notes: &'static str,
    summary: &'static str,
    title: &'static str,
    what: &'static str,
    why: &'static str,
}

/// A template for the example of a redundant-field rule: a file holding a
/// block of one kind, whose fields are written in canonical order, with the
/// redundant field placed among them by the kind's field order.
#[derive(Debug)]
struct Template {
    /// The block's fields: key and text (whose lines after the first are
    /// indented in full).
    fields: &'static [(&'static str, &'static str)],
    /// The text before the fields.
    head: &'static str,
    /// The fields' indentation.
    indent: &'static str,
    /// The block kind's id.
    kind: &'static str,
    /// Localisation for the keys the file uses.
    localisation: &'static str,
    /// The block's own name (for a rule whose value is its name).
    owner: &'static str,
    path: &'static str,
    /// The text after the fields.
    tail: &'static str,
}

/// Templates for the redundant-field rules' examples; see [`PREFERRED_KINDS`].
const TEMPLATES: &[Template] = &[
    Template {
        fields: &[
            ("icon", "icon = GFX_modifiers_generic_construction"),
            ("stability_factor", "stability_factor = 0.05"),
        ],
        head: "EXA_reconstruction = {\n",
        indent: "\t",
        kind: "dynamic_modifier",
        localisation: "\u{feff}l_english:\n EXA_reconstruction:0 \"Reconstruction\"\n",
        owner: "",
        path: "common/dynamic_modifiers/example.txt",
        tail: "}\n",
    },
    Template {
        fields: &[
            ("id", "id = EXA_national_plan"),
            ("icon", "icon = GFX_goal_generic_political_pressure"),
            ("x", "x = 5"),
            ("y", "y = 0"),
            ("cost", "cost = 10"),
            (
                "completion_reward",
                "completion_reward = { add_political_power = 120 }",
            ),
        ],
        head: "focus_tree = {\n\tid = EXA_focus_tree\n\n\tfocus = {\n",
        indent: "\t\t",
        kind: "focus",
        localisation: "\u{feff}l_english:\n EXA_national_plan:0 \"National Plan\"\n",
        owner: "",
        path: "common/national_focus/example.txt",
        tail: "\t}\n}\n",
    },
    Template {
        fields: &[
            ("id", "id = EXA_focus_tree"),
            (
                "focus",
                "focus = {\n\t\tid = EXA_national_plan\n\t\tx = 5\n\t\ty = 0\n\t\tcost = 10\n\t}",
            ),
        ],
        head: "focus_tree = {\n",
        indent: "\t",
        kind: "focus_tree",
        localisation: "\u{feff}l_english:\n EXA_national_plan:0 \"National Plan\"\n",
        owner: "",
        path: "common/national_focus/example.txt",
        tail: "}\n",
    },
    Template {
        fields: &[
            ("icon", "icon = generic_industry"),
            ("available", "available = { has_war = no }"),
            ("cost", "cost = 50"),
            (
                "complete_effect",
                "complete_effect = {\n\t\t\tadd_offsite_building = { type = industrial_complex level = 1 }\n\t\t}",
            ),
        ],
        head: "EXA_decisions = {\n\tEXA_build_factory = {\n",
        indent: "\t\t",
        kind: "decision",
        localisation: "",
        owner: "",
        path: "common/decisions/example.txt",
        tail: "\t}\n}\n",
    },
    Template {
        fields: &[
            ("icon", "icon = generic_industry"),
            ("picture", "picture = GFX_decision_cat_generic_industry"),
            ("allowed", "allowed = { tag = EXA }"),
        ],
        head: "EXA_decisions = {\n",
        indent: "\t",
        kind: "decision_category",
        localisation: "",
        owner: "",
        path: "common/decisions/categories/example.txt",
        tail: "}\n",
    },
    Template {
        fields: &[
            ("id", "id = example.1"),
            ("title", "title = example.1.t"),
            ("desc", "desc = example.1.d"),
            ("picture", "picture = GFX_report_event_generic_read_write"),
            ("is_triggered_only", "is_triggered_only = yes"),
            (
                "option",
                "option = {\n\t\tname = example.1.a\n\t\tadd_political_power = 50\n\t}",
            ),
        ],
        head: "add_namespace = example\n\ncountry_event = {\n",
        indent: "\t",
        kind: "event",
        localisation: EVENT_LOCALISATION,
        owner: "",
        path: "events/example.txt",
        tail: "}\n",
    },
    Template {
        fields: &[
            ("name", "name = example.1.a"),
            ("add_political_power", "add_political_power = 50"),
        ],
        head: "add_namespace = example\n\ncountry_event = {\n\tid = example.1\n\ttitle = example.1.t\n\tdesc = example.1.d\n\tis_triggered_only = yes\n\toption = {\n",
        indent: "\t\t",
        kind: "event_option",
        localisation: EVENT_LOCALISATION,
        owner: "",
        path: "events/example.txt",
        tail: "\t}\n}\n",
    },
    Template {
        fields: &[
            ("allowed", "allowed = { original_tag = EXA }"),
            ("modifier", "modifier = { consumer_goods_factor = -0.1 }"),
        ],
        head: "ideas = {\n\tcountry = {\n\t\tEXA_war_economy = {\n",
        indent: "\t\t\t",
        kind: "idea",
        localisation: "\u{feff}l_english:\n EXA_war_economy:0 \"War Economy\"\n",
        owner: "EXA_war_economy",
        path: "common/ideas/example.txt",
        tail: "\t\t}\n\t}\n}\n",
    },
    Template {
        fields: &[
            ("name", "name = EXA_john_smith"),
            (
                "portraits",
                "portraits = {\n\t\t\tcivilian = { large = GFX_portrait_generic }\n\t\t}",
            ),
            (
                "country_leader",
                "country_leader = {\n\t\t\tideology = liberalism\n\t\t\texpire = \"1965.1.1.1\"\n\t\t}",
            ),
        ],
        head: "characters = {\n\tEXA_john_smith = {\n",
        indent: "\t\t",
        kind: "character",
        localisation: "",
        owner: "",
        path: "common/characters/example.txt",
        tail: "\t}\n}\n",
    },
];

/// Localisation for the keys of the event templates.
const EVENT_LOCALISATION: &str = "\u{feff}l_english:
 example.1.t:0 \"The Example Crisis\"
 example.1.d:0 \"Something has happened.\"
 example.1.a:0 \"Very well.\"
";

/// A mod to run hearty on, in a temporary folder.
struct Mod {
    /// Removed when the mod is dropped.
    _dir: tempfile::TempDir,
    /// The mod's folder.
    root: PathBuf,
}

impl Mod {
    /// A mod in `my_mod` in a temporary folder, holding `files` and, unless
    /// they have one, [`DESCRIPTOR`].
    fn new<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("my_mod");
        let mut descriptor = false;
        for (path, text) in files {
            assert!(
                !text.contains('\\') && !path.contains('\\'),
                "{path}: output paths are made portable by turning `\\` into `/`, so examples \
                 can't hold one"
            );
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            descriptor |= path.ends_with("descriptor.mod");
        }
        if !descriptor {
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(root.join("descriptor.mod"), DESCRIPTOR).unwrap();
        }
        Self { _dir: dir, root }
    }

    /// The base game's folder, if the example has one: its files are
    /// written at `../game/...`, beside the mod's folder.
    fn game(&self) -> Option<PathBuf> {
        let game = self.root.parent()?.join("game");
        game.is_dir().then_some(game)
    }

    /// A `hearty` command with `args` run in the mod's folder, as
    /// [`hearty`] makes it, with the mod's base game if it has one.
    fn hearty(&self, args: &[&str], cache: &Path) -> Command {
        let mut command = hearty(&self.root, args, cache);
        if let Some(game) = self.game() {
            command.env("HEARTY_GAME_DIR", game);
        }
        command
    }

    /// The text of the mod's file at `path`.
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap()
    }
}

/// What a run of hearty printed, with portable paths (see [`portable`]).
struct Run {
    /// stdout and stderr together, as a terminal shows them.
    output: String,
    success: bool,
}

/// A `hearty` command with `args`, run in `cwd`, linting with the version
/// cache in `cache` and no base game, in colour, and never reaching the
/// network.
fn hearty(cwd: &Path, args: &[&str], cache: &Path) -> Command {
    let mut command = Command::new(BINARY);
    command
        .current_dir(cwd)
        .args(args)
        .env("HEARTY_CACHE_DIR", cache)
        // No steamcmd to run: the cache is fresh anyway.
        .env("PATH", cache)
        .env("HEARTY_GAME_DIR", "")
        .env("CLICOLOR_FORCE", "1")
        .env_remove("NO_COLOR")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy");
    for var in ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"] {
        command.env(var, DEAD_PROXY);
    }
    command
}

/// Runs `command`, capturing its stdout and stderr together, in the order
/// they were printed, as a terminal shows them.
fn run(mut command: Command) -> Run {
    let (mut reader, writer) = std::io::pipe().unwrap();
    command.stdout(writer.try_clone().unwrap()).stderr(writer);
    let mut child = command.spawn().unwrap();
    // The command holds the pipe's write ends: drop them, or reading never
    // ends.
    drop(command);
    let mut output = String::new();
    reader.read_to_string(&mut output).unwrap();
    Run {
        output: portable(&output),
        success: child.wait().unwrap().success(),
    }
}

/// Runs `command`, a lint (which writes nothing), returning its stdout, its
/// diagnostics (its stderr but the error closing the run, if it failed) and
/// that error (empty if it passed).
fn lint_run(mut command: Command) -> (String, String, String) {
    let output = command.output().unwrap();
    let stdout = portable(&String::from_utf8(output.stdout).unwrap());
    let stderr = portable(&String::from_utf8(output.stderr).unwrap());
    let mut lines: Vec<&str> = stderr.lines().collect();
    let mut closing = String::new();
    if !output.status.success() {
        closing = lines.pop().unwrap_or_default().to_owned();
        assert!(
            closing.starts_with("Error: \"lint found "),
            "{stdout}{stderr}"
        );
    }
    let diagnostics = lines.iter().map(|line| format!("{line}\n")).collect();
    (stdout, diagnostics, closing)
}

/// `output` as it reads on every platform: `/` in paths, the binary called
/// `hearty`, and without the line saying how long the run took.
fn portable(output: &str) -> String {
    output
        .replace('\\', "/")
        .replace("hearty.exe", "hearty")
        .lines()
        .filter(|line| !line.starts_with("Finished in "))
        .map(|line| format!("{line}\n"))
        .collect()
}

/// `text` without ANSI escapes.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('\x1b') {
        out.push_str(&rest[..start]);
        let end = rest[start..].find('m').unwrap();
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// `text` escaped for HTML.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The style ANSI SGR escapes set: bold, dim, italic, underline and a
/// foreground colour of the 16 (0 to 15).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Style {
    bold: bool,
    dim: bool,
    fg: Option<u8>,
    italic: bool,
    underline: bool,
}

impl Style {
    /// The CSS classes of the style (see `docs/style.css`).
    fn classes(self) -> String {
        let mut classes = Vec::new();
        if let Some(fg) = self.fg {
            classes.push(format!("fg{fg}"));
        }
        for (on, class) in [
            (self.bold, "bold"),
            (self.dim, "dim"),
            (self.italic, "italic"),
            (self.underline, "underline"),
        ] {
            if on {
                classes.push(class.to_owned());
            }
        }
        classes.join(" ")
    }

    /// Applies the SGR parameters `params` (the text between `ESC [` and
    /// `m`). Panics on anything else, so that the site never shows an escape
    /// it doesn't style.
    fn apply(&mut self, params: &str) {
        let codes: Vec<u8> = params
            .split(';')
            .map(|code| {
                if code.is_empty() {
                    0
                } else {
                    code.parse().unwrap()
                }
            })
            .collect();
        for code in codes {
            match code {
                0 => *self = Self::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.underline = true,
                22 => (self.bold, self.dim) = (false, false),
                23 => self.italic = false,
                24 => self.underline = false,
                30..=37 => self.fg = Some(code - 30),
                39 => self.fg = None,
                90..=97 => self.fg = Some(code - 90 + 8),
                _ => panic!("unsupported ANSI SGR code {code} in {params:?}"),
            }
        }
    }
}

/// `text` with its ANSI SGR escapes turned into HTML spans (see [`Style`]),
/// escaped for HTML.
fn ansi_to_html(text: &str) -> String {
    fn push(out: &mut String, piece: &str, style: Style) {
        if piece.is_empty() {
        } else if style == Style::default() {
            out.push_str(&escape(piece));
        } else {
            let classes = style.classes();
            out.push_str(&format!(
                "<span class=\"{classes}\">{}</span>",
                escape(piece)
            ));
        }
    }
    let mut out = String::new();
    let mut style = Style::default();
    let mut rest = text;
    while let Some(start) = rest.find('\x1b') {
        push(&mut out, &rest[..start], style);
        let escape_sequence = &rest[start..];
        assert!(
            escape_sequence.starts_with("\x1b["),
            "unsupported escape in {text:?}"
        );
        let end = escape_sequence.find('m').unwrap();
        style.apply(&escape_sequence[2..end]);
        rest = &escape_sequence[end + 1..];
    }
    push(&mut out, rest, style);
    out
}

/// A temp `HEARTY_CACHE_DIR` holding a fresh version cache listing
/// [`CACHED_BRANCHES`].
fn seeded_cache() -> tempfile::TempDir {
    let dir = tempfile::TempDir::new().unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let branches: serde_json::Map<String, Value> = CACHED_BRANCHES
        .iter()
        .map(|branch| ((*branch).to_owned(), json!({})))
        .collect();
    let cache = json!({
        "data": { "394360": { "depots": { "branches": branches } } },
        "fetched_at_secs": now,
    });
    std::fs::write(
        dir.path().join("hoi4-version-cache.json"),
        cache.to_string(),
    )
    .unwrap();
    dir
}

/// What `hearty --rules-json` prints.
fn rules_json() -> Value {
    let output = Command::new(BINARY).arg("--rules-json").output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

/// `prose` with each `{{name}}` replaced by the constant `name`.
fn fill(prose: &str, constants: &Value) -> String {
    let mut out = prose.to_owned();
    for (name, value) in constants.as_object().unwrap() {
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        out = out.replace(&format!("{{{{{name}}}}}"), &value);
    }
    assert!(!out.contains("{{"), "unknown constant in {out:?}");
    out
}

/// The summary's `Changes:` line in `output`, its changes listed.
fn changes(output: &str) -> Vec<String> {
    output
        .lines()
        .find_map(|line| line.strip_prefix("Changes: "))
        .map(|line| line.split(", ").map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Runs `example` and checks it does what it says (see [`Example`]),
/// returning it as the site shows it.
fn run_example(example: &Example, cache: &Path) -> Value {
    let files = example.files.iter().map(|file| (file.path, file.text));
    let mod_ = Mod::new(files);
    let command = format!("hearty {}", example.args.join(" "));
    let output = if example.diagnostics_only {
        lint_run(mod_.hearty(example.args, cache)).1
    } else {
        run(mod_.hearty(example.args, cache)).output
    };
    let text = plain(&output);
    for expected in example.expect {
        assert!(
            text.contains(expected),
            "{command}: no {expected:?} in\n{text}"
        );
    }
    let formats = example.args.contains(&"--format");
    let writes = formats || example.args.contains(&"--fix");
    if let Some(expected) = example.changes {
        assert_eq!(changes(&text), expected, "{command}:\n{text}");
        if expected.is_empty() {
            assert!(
                text.contains("all files already formatted") || text.contains("Nothing to fix"),
                "{command}:\n{text}"
            );
        }
    }
    if formats {
        // What `--format` wrote is formatted: `--check` with the same
        // options passes.
        let args: Vec<&str> = example
            .args
            .iter()
            .map(|&arg| if arg == "--format" { "--check" } else { arg })
            .collect();
        let check = run(mod_.hearty(&args, cache));
        assert!(
            check.success,
            "{command} is not idempotent:\n{}",
            check.output
        );
    }
    let files: Vec<Value> = example
        .files
        .iter()
        .filter(|file| file.shown)
        .map(|file| {
            let after = mod_.read(file.path);
            if !writes {
                assert_eq!(after, file.text, "{command} changed {}", file.path);
            }
            json!({
                "after": writes.then_some(after),
                "before": file.text,
                "path": file.path,
            })
        })
        .collect();
    json!({
        "after_command": writes.then_some(&command),
        "command": command,
        "files": files,
        "output": ansi_to_html(&output),
        "title": (!example.title.is_empty()).then_some(example.title),
    })
}

/// Runs the example of the redundant-field `rule` (from `hearty
/// --rules-json`): the field in a block of the first of
/// [`PREFERRED_KINDS`] it applies to, written from [`TEMPLATES`]. Checks
/// that `--lint` reports it and nothing else, and that `--fix` removes its
/// line and nothing else.
fn redundant_example(rule: &Value, kinds: &BTreeMap<String, Value>, cache: &Path) -> Value {
    let id = rule["id"].as_str().unwrap();
    let key = rule["key"].as_str().unwrap();
    let rule_kinds: Vec<&str> = rule["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| kind.as_str().unwrap())
        .collect();
    let kind = PREFERRED_KINDS
        .iter()
        .find(|kind| rule_kinds.contains(kind))
        .unwrap_or_else(|| panic!("{id}: add its kinds of block to PREFERRED_KINDS"));
    let template = TEMPLATES
        .iter()
        .find(|template| template.kind == *kind)
        .unwrap_or_else(|| panic!("{id}: add a template for {kind} to TEMPLATES"));
    // A field of any value takes the template's own (which it must have),
    // in a block holding the pairs it needs.
    let any = rule["value_kind"] == "any_when";
    let when: Vec<&str> = rule["when"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| pair.as_str().unwrap())
        .collect();
    let field = if any {
        let (_, text) = template
            .fields
            .iter()
            .find(|(other, _)| *other == key)
            .unwrap_or_else(|| panic!("{id}: give the {kind} template a {key}"));
        (*text).to_owned()
    } else {
        let value = rule["value"]
            .as_str()
            .map_or_else(|| template.owner.to_owned(), str::to_owned);
        assert!(!value.is_empty(), "{id}: give the {kind} template an owner");
        format!("{key} = {value}")
    };
    let needed = |other: &str| {
        when.iter()
            .any(|pair| pair.split(" = ").next() == Some(other))
    };

    // The field goes before the first field that comes after it in the
    // kind's order (fields not in it come last), replacing any field of the
    // same key.
    let order: Vec<&str> = kinds[*kind]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap())
        .collect();
    let rank = |key: &str| {
        order
            .iter()
            .position(|&field| field == key)
            .unwrap_or(usize::MAX)
    };
    let mut lines: Vec<&str> = Vec::new();
    let mut placed = false;
    for &(other, text) in template
        .fields
        .iter()
        .filter(|(other, _)| *other != key && !needed(other))
    {
        if !placed && rank(other) > rank(key) {
            lines.push(&field);
            placed = true;
        }
        lines.push(text);
    }
    if !placed {
        lines.push(&field);
    }
    // The pairs it needs go first, out of the field's way.
    for pair in when.iter().rev() {
        lines.insert(0, pair);
    }
    let body: String = lines
        .iter()
        .map(|line| format!("{}{line}\n", template.indent))
        .collect();
    let before = format!("{}{body}{}", template.head, template.tail);
    let line = format!("{}{field}\n", template.indent);
    let expected_after = before.replacen(&line, "", 1);
    assert_ne!(before, expected_after);

    let mut files = vec![(template.path, before.as_str())];
    if !template.localisation.is_empty() {
        files.push((LOCALISATION, template.localisation));
    }
    let linted = Mod::new(files.iter().copied());
    let (stdout, diagnostics, closing) = lint_run(hearty(&linted.root, &["--lint"], cache));
    let text = plain(&format!("{stdout}{diagnostics}{closing}"));
    let explanation = rule["explanation"].as_str().unwrap();
    for expected in [
        format!("`{field}` has no effect: {explanation}."),
        "Found 0/".to_owned(),
        "Found 1 redundant fields (1 fixable with --fix).".to_owned(),
        "lint found 1 problem(s)".to_owned(),
    ] {
        assert!(text.contains(&expected), "{id}: no {expected:?} in\n{text}");
    }

    let fixed = Mod::new(files.iter().copied());
    let fix = run(hearty(&fixed.root, &["--fix"], cache));
    assert!(fix.success, "{id}:\n{}", fix.output);
    assert_eq!(changes(&fix.output), ["1 redundant field removed"], "{id}");
    let after = fixed.read(template.path);
    assert_eq!(after, expected_after, "{id}");

    json!({
        "after_command": "hearty --fix",
        "command": "hearty --lint",
        "files": [{ "after": after, "before": before, "path": template.path }],
        "output": ansi_to_html(&diagnostics),
        "title": null,
    })
}

/// The names of the kinds of block the redundant-field `rule` applies to:
/// `Decision, Event`.
fn kind_names(rule: &Value, kinds: &BTreeMap<String, Value>) -> String {
    rule["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| kinds[kind.as_str().unwrap()]["name"].as_str().unwrap())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The field a redundant-field `rule` (from `hearty --rules-json`) reports,
/// as written: `fire_only_once = no`.
fn redundant_field(rule: &Value) -> String {
    let key = rule["key"].as_str().unwrap();
    if rule["value_kind"] == "any_when" {
        return key.to_owned();
    }
    rule["value"].as_str().map_or_else(
        || format!("{key} = <block name>"),
        |value| format!("{key} = {value}"),
    )
}

/// The site's one rule for redundant fields, listing every field the code
/// describes (`rules`, from `hearty --rules-json`) with the kinds of block
/// it applies to. Every field's example is run, so each is checked to be
/// reported by `--lint` and removed by `--fix`, but only the one of
/// [`SHOWN_REDUNDANT_FIELD`] is shown.
fn redundant_fields_rule(rules: &[Value], kinds: &BTreeMap<String, Value>, cache: &Path) -> Value {
    let examples: Vec<Value> = rules
        .par_iter()
        .map(|rule| redundant_example(rule, kinds, cache))
        .collect();
    let shown = rules
        .iter()
        .position(|rule| rule["id"] == SHOWN_REDUNDANT_FIELD)
        .unwrap_or_else(|| panic!("no redundant field {SHOWN_REDUNDANT_FIELD}"));
    let fields: Vec<Value> = rules
        .iter()
        .map(|rule| {
            let mut why = rule["explanation"].as_str().unwrap().to_owned();
            if let Some(first) = why.get(..1) {
                why.replace_range(..1, &first.to_uppercase());
            }
            let mut where_ = kind_names(rule, kinds);
            if rule["value_kind"] == "own_name" {
                where_.push_str(" (with no `name` field)");
            }
            let when: Vec<String> = rule["when"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| format!("`{}`", pair.as_str().unwrap()))
                .collect();
            if !when.is_empty() {
                where_.push_str(&format!(" (with {})", when.join(" and ")));
            }
            json!({
                "applies_to": rule["kinds"],
                "field": redundant_field(rule),
                "id": rule["id"],
                "repeatable": rule["repeatable"],
                "where": where_,
                "why": format!("{why}."),
            })
        })
        .collect();
    // Every kind of block some field applies to, alphabetically.
    let applies_to: Vec<&String> = kinds
        .keys()
        .filter(|kind| {
            rules.iter().any(|rule| {
                rule["kinds"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|other| other == kind.as_str())
            })
        })
        .collect();
    json!({
        "applies_to": applies_to,
        "category": "lint",
        "examples": [examples[shown].clone()],
        "fields": fields,
        "fix": true,
        "group": "redundant",
        "id": "redundant_fields",
        "notes": "- Only the definition block's own fields count, not those of a block nested \
in it: a decision's `fire_only_once`, not one inside its `complete_effect`.
- Values compare as the game reads them: ASCII case-insensitively (`No` is `no`), quotes \
    aside (`\"no\"` is `no`), and by value when both are numbers (`0.0` is `0`, but `5e1` is not \
`50`). Keys are case-sensitive, and only plain `=` assignments count.
- A block value must hold exactly the entries shown, in any order.
- A field that may only appear once in a block is reported only where it does: removing one \
    of several could change which one the game uses. Fields marked as repeatable are reported \
each time.
- [`--fix`](#--fix) removes each field with its line, tidying the blank lines around it. \
    It never deletes a comment: a field with a comment inside it, or after it on its line, is \
    reported but left in place, and comment lines above it stay.",
        "summary": "Fields set to their default value, or that otherwise have no effect.",
        "title": "Redundant fields",
        "what": "Reports fields that change nothing: a field set to the value the game uses \
    when it is missing, such as `fire_only_once = no` in a decision, or a trigger block that is \
    always true. These are the fields it knows, and the blocks each applies to:",
        "why": "A field that changes nothing only makes the block longer, and a reader may take \
    it to matter.",
    })
}

/// The site's entry for a rule described in [`RULES`].
fn described_rule(rule: &Rule, constants: &Value, cache: &Path) -> Value {
    let category = GROUPS
        .iter()
        .find(|group| group.id == rule.group)
        .unwrap()
        .category;
    let examples: Vec<Value> = rule
        .examples
        .par_iter()
        .map(|example| run_example(example, cache))
        .collect();
    json!({
        "applies_to": [],
        "category": category,
        "examples": examples,
        "fix": rule.fix,
        "group": rule.group,
        "id": rule.id,
        "notes": fill(rule.notes, constants),
        "summary": fill(rule.summary, constants),
        "title": rule.title,
        "what": fill(rule.what, constants),
        "why": fill(rule.why, constants),
    })
}

/// The overview's example: `hearty my_mod` run beside a fake Hearts of Iron
/// IV (see `tests/fake_game`), showing all its output.
fn overview(cache: &Path) -> Value {
    let mod_ = Mod::new(OVERVIEW.iter().map(|file| (file.path, file.text)));
    let parent = mod_.root.parent().unwrap();
    copy_dir::copy_dir("tests/fake_game", parent.join("Hearts of Iron IV")).unwrap();
    let mut command = hearty(parent, &["my_mod"], cache);
    command.env("HEARTY_GAME_DIR", "Hearts of Iron IV");
    let result = run(command);
    assert!(!result.success);
    let text = plain(&result.output);
    for expected in [
        "does not match latest HOI4 1.17.3.",
        "\"example.1.a\" not localised in: english.",
        "`fire_only_once = no` has no effect",
        "Read 2 localisation files of the base game from Hearts of Iron IV.",
    ] {
        assert!(text.contains(expected), "no {expected:?} in\n{text}");
    }
    json!({
        "after_command": null,
        "command": "hearty my_mod",
        "files": OVERVIEW.iter().map(|file| json!({
            "after": null,
            "before": file.text,
            "path": file.path,
        })).collect::<Vec<_>>(),
        "output": ansi_to_html(&result.output),
        "title": null,
    })
}

/// The options (from `hearty --rules-json`) with the details and examples
/// described here.
fn options(code: &Value, cache: &Path) -> Vec<Value> {
    let details: BTreeMap<&str, &str> = OPTION_DETAILS.iter().copied().collect();
    let examples: BTreeMap<&str, &[Example]> = OPTION_EXAMPLES.iter().copied().collect();
    let options = code["options"].as_array().unwrap();
    let ids: BTreeSet<&str> = options
        .iter()
        .map(|option| option["id"].as_str().unwrap())
        .collect();
    for id in details.keys().chain(examples.keys()) {
        assert!(ids.contains(id), "no option {id}");
    }
    options
        .iter()
        .map(|option| {
            let id = option["id"].as_str().unwrap();
            let mut option = option.clone();
            option["details"] = json!(details.get(id));
            option["examples"] = examples
                .get(id)
                .map(|examples| {
                    examples
                        .par_iter()
                        .map(|example| run_example(example, cache))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
                .into();
            option
        })
        .collect()
}

/// The environment variables (from `hearty --rules-json`), described.
fn environment(code: &Value) -> Vec<Value> {
    let described: BTreeMap<&str, &str> = ENVIRONMENT.iter().copied().collect();
    let variables = code["environment"].as_array().unwrap();
    assert_eq!(
        variables.len(),
        described.len(),
        "describe every variable in ENVIRONMENT"
    );
    variables
        .iter()
        .map(|variable| {
            let name = variable["name"].as_str().unwrap();
            let mut variable = variable.clone();
            variable["description"] = json!(
                described
                    .get(name)
                    .unwrap_or_else(|| panic!("describe {name} in ENVIRONMENT"))
            );
            variable
        })
        .collect()
}

/// `hearty --help`, in colour.
fn usage() -> String {
    let mut command = Command::new(BINARY);
    command
        .arg("--help")
        .env("CLICOLOR_FORCE", "1")
        .env_remove("NO_COLOR");
    let result = run(command);
    assert!(result.success);
    ansi_to_html(&result.output)
}

/// The site's data: everything the page shows.
fn site_data(cache: &Path) -> Value {
    let code = rules_json();
    let constants = &code["constants"];
    let kinds: BTreeMap<String, Value> = code["block_kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| (kind["id"].as_str().unwrap().to_owned(), kind.clone()))
        .collect();
    let described = |category: &str| -> Vec<Value> {
        RULES
            .par_iter()
            .filter(|rule| {
                GROUPS
                    .iter()
                    .any(|group| group.id == rule.group && group.category == category)
            })
            .map(|rule| described_rule(rule, constants, cache))
            .collect()
    };
    let mut rules = described("lint");
    rules.push(redundant_fields_rule(
        code["redundant_rules"].as_array().unwrap(),
        &kinds,
        cache,
    ));
    rules.extend(described("format"));
    let groups: Vec<Value> = GROUPS
        .iter()
        .map(|group| {
            json!({
                "category": group.category,
                "id": group.id,
                "intro": fill(group.intro, constants),
                "name": group.name,
            })
        })
        .collect();
    json!({
        "block_kinds": code["block_kinds"],
        "constants": constants,
        "environment": environment(&code),
        "groups": groups,
        "options": options(&code, cache),
        "overview": overview(cache),
        "rules": rules,
        "usage": usage(),
    })
}

/// The site's data file holding `data`.
fn data_file(data: &Value) -> String {
    format!(
        "// The rules site's data, generated by tests/docs.rs from hearty's code and output: do \
         not edit.\n// Regenerate it with `HEARTY_BLESS=1 cargo test --test docs`.\n\
         window.HEARTY = {};\n",
        serde_json::to_string_pretty(data).unwrap()
    )
}

/// Every anchor the page has for `data`: the ids of `page` (the HTML of
/// `docs/index.html`) and those `docs/app.js` makes for the data, each in
/// the order made.
fn anchors(data: &Value, page: &str) -> Vec<String> {
    let mut anchors: Vec<String> = page
        .split(" id=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().to_owned())
        .collect();
    let each = |key: &str| data[key].as_array().unwrap().iter();
    anchors.extend(each("groups").map(|group| format!("group-{}", group["id"].as_str().unwrap())));
    anchors.extend(each("rules").map(|rule| rule["id"].as_str().unwrap().to_owned()));
    // The rows of the redundant-fields rule's table of fields.
    anchors.extend(each("rules").flat_map(|rule| {
        rule["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|field| field["id"].as_str().unwrap().to_owned())
    }));
    anchors.extend(
        each("block_kinds").map(|kind| format!("field_order_{}", kind["id"].as_str().unwrap())),
    );
    anchors.extend(each("options").map(|option| {
        option["long"].as_str().map_or_else(
            || option["id"].as_str().unwrap().to_owned(),
            |long| format!("--{long}"),
        )
    }));
    anchors
        .extend(each("environment").map(|variable| variable["name"].as_str().unwrap().to_owned()));
    anchors
}

/// The `#id` targets of the links in the Markdown `text`.
fn link_targets(text: &str) -> Vec<String> {
    text.split("](#")
        .skip(1)
        .map(|rest| rest.split(')').next().unwrap().to_owned())
        .collect()
}

/// The targets of the `href="#id"` links written out in full in `html` (or
/// in the strings of a script making HTML): not those whose id a script
/// adds, as in `'href="#' + id`.
fn href_targets(html: &str) -> Vec<String> {
    html.split("href=\"#")
        .skip(1)
        .filter_map(|rest| {
            let end = rest.find(['"', '\''])?;
            rest[end..].starts_with('"').then(|| rest[..end].to_owned())
        })
        .collect()
}

/// Checks that no anchor of the page is made twice, and that every link to
/// one leads somewhere: those of the page, of its script, of the prose in
/// `data`, and those of [`LINKING_FILES`] into the site (as the README's to
/// its sections).
fn check_links(data: &Value) {
    let page = std::fs::read_to_string(PAGE_FILE).unwrap();
    let made = anchors(data, &page);
    let anchors: BTreeSet<&String> = made.iter().collect();
    assert_eq!(
        anchors.len(),
        made.len(),
        "an anchor is made twice: {made:?}"
    );

    let mut prose = String::new();
    collect_strings(data, &mut prose);
    let script = std::fs::read_to_string(SCRIPT_FILE).unwrap();
    let mut links: Vec<(String, String)> = link_targets(&prose)
        .into_iter()
        .map(|target| ("the site's data".to_owned(), target))
        .chain(
            href_targets(&page)
                .into_iter()
                .map(|target| (PAGE_FILE.to_owned(), target)),
        )
        .chain(
            href_targets(&script)
                .into_iter()
                .map(|target| (SCRIPT_FILE.to_owned(), target)),
        )
        .collect();
    for file in LINKING_FILES {
        let text = std::fs::read_to_string(file).unwrap();
        assert!(
            text.contains(SITE_URL),
            "{file} doesn't link to the site at {SITE_URL}: has it moved?"
        );
        let from_site = format!("{SITE_URL}#");
        links.extend(text.split(&from_site).skip(1).map(|rest| {
            let end = rest.find([')', '"', '>', ' ']).unwrap_or(rest.len());
            ((*file).to_owned(), rest[..end].to_owned())
        }));
    }
    for (file, target) in links {
        assert!(
            target.is_empty() || anchors.contains(&target),
            "a link in {file} leads to #{target}, which the page doesn't have"
        );
    }
}

/// Appends every string in `value` to `out`.
fn collect_strings(value: &Value, out: &mut String) {
    match value {
        Value::String(text) => {
            out.push_str(text);
            out.push('\n');
        }
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, out)),
        Value::Object(fields) => fields
            .values()
            .for_each(|field| collect_strings(field, out)),
        Value::Bool(_) | Value::Null | Value::Number(_) => {}
    }
}

/// The rules site's data is what the code and hearty's output make it; see
/// the module docs. With [`BLESS_VAR`] set to `1`, writes it instead.
#[test]
fn rules_site_is_up_to_date() {
    // The published crate leaves `docs/` out (see `exclude` in `Cargo.toml`).
    if !Path::new(PAGE_FILE).is_file() {
        println!("{PAGE_FILE} is missing (as in the published crate): nothing to check");
        return;
    }
    let cache = seeded_cache();
    let data = site_data(cache.path());
    check_links(&data);
    let expected = data_file(&data);
    let path = Path::new(DATA_FILE);
    let committed = std::fs::read_to_string(path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    if committed == expected {
        return;
    }
    if std::env::var(BLESS_VAR).is_ok_and(|value| value == "1") {
        std::fs::write(path, &expected).unwrap();
        return;
    }
    let line = committed
        .lines()
        .zip(expected.lines())
        .position(|(committed, expected)| committed != expected)
        .unwrap_or_else(|| committed.lines().count().min(expected.lines().count()));
    panic!(
        "{DATA_FILE} is out of date (first difference on line {}): regenerate it with \
         `{BLESS_VAR}=1 cargo test --test docs`\n  committed: {:?}\n  generated: {:?}",
        line + 1,
        committed.lines().nth(line).unwrap_or_default(),
        expected.lines().nth(line).unwrap_or_default(),
    );
}

/// The README's usage section is what `hearty --help` prints. With
/// [`BLESS_VAR`] set to `1`, writes it instead, keeping the README's line
/// endings.
#[test]
fn readme_usage_is_up_to_date() {
    let mut command = Command::new(BINARY);
    command
        .arg("--help")
        .env("NO_COLOR", "1")
        .env_remove("CLICOLOR_FORCE");
    let help = run(command);
    assert!(help.success);
    let expected = plain(&help.output);

    let original = std::fs::read_to_string(README_FILE).unwrap();
    let readme = original.replace("\r\n", "\n");
    let start = readme
        .find(README_USAGE)
        .unwrap_or_else(|| panic!("{README_FILE} has no {README_USAGE:?}"))
        + README_USAGE.len();
    let end = start
        + readme[start..]
            .find("```")
            .unwrap_or_else(|| panic!("{README_FILE}'s usage block isn't closed"));
    if readme[start..end] == expected {
        return;
    }
    if std::env::var(BLESS_VAR).is_ok_and(|value| value == "1") {
        let mut blessed = format!("{}{expected}{}", &readme[..start], &readme[end..]);
        if original.contains("\r\n") {
            blessed = blessed.replace('\n', "\r\n");
        }
        std::fs::write(README_FILE, blessed).unwrap();
        return;
    }
    panic!(
        "{README_FILE}'s usage is not `hearty --help`: regenerate it with \
         `{BLESS_VAR}=1 cargo test --test docs`\n  committed:\n{}\n  generated:\n{expected}",
        &readme[start..end],
    );
}

/// Every lint diagnostic (a struct deriving miette's `Diagnostic`), every
/// script lint (a variant of `Lint` in `src/lint.rs`) and every kind of
/// formatting change (a variant of `Change` in `src/report.rs`) in `src/` is
/// described by a rule of the site.
#[test]
fn every_lint_and_change_is_documented() {
    // Redundant fields are the rules the code describes; their fix is
    // theirs.
    let documented: BTreeSet<&str> = RULES
        .iter()
        .flat_map(|rule| rule.code.iter().copied())
        .chain(["RedundantField", "RedundantRemoved"])
        .collect();
    let mut found = BTreeSet::new();
    for entry in std::fs::read_dir("src").unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let mut deriving = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with("#[derive(") && line.contains("Diagnostic") {
                deriving = true;
            } else if deriving
                && let Some(rest) = line
                    .strip_prefix("pub struct ")
                    .or_else(|| line.strip_prefix("struct "))
            {
                let name = rest.split([' ', '{', '<', ';']).next().unwrap();
                found.insert(name.to_owned());
                deriving = false;
            }
        }
    }
    // The script lints, each a variant of `Lint` in `src/lint.rs`.
    let lints = std::fs::read_to_string("src/lint.rs").unwrap();
    let body = lints
        .split("pub enum Lint {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    found.extend(
        body.lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//") && line.ends_with(','))
            .map(|line| line.trim_end_matches(',').to_owned()),
    );
    let report = std::fs::read_to_string("src/report.rs").unwrap();
    let body = report
        .split("pub enum Change {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    found.extend(
        body.lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//") && line.ends_with(','))
            // A lint's fixes are its rule's.
            .filter(|line| !line.starts_with("Fixed("))
            .map(|line| line.trim_end_matches(',').to_owned()),
    );
    assert!(
        found.contains("MissingLocalisation")
            && found.contains("SpacingFixed")
            && found.contains("BareWord")
    );
    let undocumented: Vec<&String> = found
        .iter()
        .filter(|name| !documented.contains(name.as_str()))
        .collect();
    assert!(
        undocumented.is_empty(),
        "describe {undocumented:?} in a rule of tests/docs.rs (see its `code`)"
    );
    let stale: Vec<&&str> = documented
        .iter()
        .filter(|name| !found.contains(**name))
        .collect();
    assert!(stale.is_empty(), "{stale:?} are no longer in src/");
}

#[test]
fn every_rule_on_the_site_can_be_skipped() {
    let code = rules_json();
    let skippable: BTreeSet<&str> = code["skippable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect();
    // The redundant-field rules are skipped together, as `redundant_fields`.
    let on_site: BTreeSet<&str> = RULES
        .iter()
        .map(|rule| rule.id)
        .chain(["redundant_fields"])
        .collect();
    assert_eq!(skippable, on_site, "`--skip` and the rules site disagree");
}

#[test]
fn ansi_escapes_become_spans() {
    assert_eq!(
        ansi_to_html("\x1b[33m⚠\x1b[0m a <b>\n\x1b[36;1;4mx\ny\x1b[0m"),
        "<span class=\"fg3\">⚠</span> a &lt;b&gt;\n<span class=\"fg6 bold underline\">x\ny</span>"
    );
    assert_eq!(plain("\x1b[2m1\x1b[0m │"), "1 │");
}
