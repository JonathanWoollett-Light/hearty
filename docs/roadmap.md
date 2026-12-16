# Roadmap: lints and formatting rules

New lints and formatting rules for hearty, drawn from the tools [Millennium Dawn](https://github.com/MillenniumDawn/Millennium-Dawn) (MD) runs in its pre-commit hooks and CI. MD checks its scripts with 57 validators (`tools/validation/`), a 4,600-line checker of common mistakes (`tools/linting/check_common_mistakes.py`) and a standardiser for each kind of definition (`tools/standardization/`). This page keeps the rules any mod could use, records which hearty now has, and says why the others were left out or are still open. It also notes where MD's own tooling gets a rule wrong, so a port doesn't copy the mistake.

It was drafted in December 2026 from MD at commit `b0423cd7c3` and HOI4 1.20.1, and the seven milestones were built the same month. File names in the MD column are under `tools/linting/`, `tools/validation/` or `tools/standardization/` in MD's repository. Each rule hearty has is described, with examples, on the [rules site](https://jonathanwoollett-light.github.io/hearty/).

| Milestone | Status | Rules |
| --- | --- | --- |
| [1. Whitespace and layout](#1-formatting-whitespace-and-layout) | Built | `indent`, `blank_lines`, `trailing_whitespace`, `line_endings`, `final_newline`, `split_definitions`; more of `blank_line_separators`, `normalise_spacing`, `join_short_blocks` and `field_order` |
| [2. Extend the current lints](#2-extend-the-current-lints) | Built, but three kinds of key | More `missing_localisation` keys and `redundant_fields` entries, `duplicate_replace_path`, `replace_path_mismatch`, `loc_spelling` |
| [3. Script the game misreads](#3-single-file-lints-script-the-game-misreads) | Built | `misnamed`, `limit_in_else`, `bare_word`, `variable_comparison`, `math_beside_value`, `fraction_scale`, `stat_effect_magnitude`, `clamp_bounds`, `effect_argument` |
| [4. Dead and redundant logic](#4-single-file-lints-dead-and-redundant-logic) | Built | Eleven rules of logic and eight of simplification |
| [5. Cross-file lints](#5-definition-index-and-cross-file-lints) | Built in part | `undefined_event`, `undefined_focus`, `undefined_idea`, `undefined_decision`, `undefined_modifier`, `duplicate_definition` |
| [6. Game vocabulary](#6-game-vocabulary) | Built in part | `unknown_trigger`, `unknown_effect`, `unknown_loc_command` |
| [7. Localisation files](#7-localisation-files) | Built | `byte_order_mark`, `loc_layout`, `loc_header`, `loc_line`, `loc_colour_code`, `loc_bracket`, `loc_placeholder` |

## How rules are chosen

- **One set of rules, on by default.** hearty is opinionated: every rule runs on every mod unless `--skip` names it, and there are no levels, configuration files or suppression comments. `--skip` is for a mod that has to turn a rule off while it catches up, or that disagrees with one; it isn't a reason to ship a rule that's often wrong. So a rule ships only if it is right for nearly every mod (say 99.9% of them). A rule that a mod would reasonably want to turn off, MD's heuristics and its warnings among them, is [left out](#left-out).
- **New problems, not old ones.** A mod with thousands of findings can't fix them before it starts using hearty. `--baseline` hides the findings a baseline file records, made by `--write-baseline` from the mod as it was, so a change is judged by the problems it adds. Findings are matched by rule, file and what they're about rather than by line, so they stay hidden when the lines above them change.
- **About how the game reads script.** Rules about how the game reads script hold in any mod. MD's systems (its economy, influence and leader rotation) and its house style (a log line in every effect, its naming schemes) are left out.
- **Checked against vanilla.** A claim MD makes about the game was checked against the game's own files where it could be. Some don't hold outside MD; see [where MD's tooling is wrong](#where-mds-tooling-is-wrong). A claim that couldn't be checked without running the game was left out rather than guessed.
- **Measured before it ships.** Each rule ran over vanilla HOI4 and the five benchmark mods with the [corpus tests](development.md#corpus-tests), and samples of its findings were read by hand, those in vanilla first, since vanilla is the nearest thing to ground truth. Each kind of false positive found became a test, or the rule was narrowed or dropped. Every rule has an entry on the rules site, which `every_lint_and_change_is_documented` enforces.

## 1. Formatting: whitespace and layout

These are MD's most-run hooks. They need nothing but the file, and `--format` and `--check` apply them like the other formatting rules. Every one changes only whitespace (the corpus tests check this), and the formatter as a whole still settles in one run.

| Rule | Does | MD |
| --- | --- | --- |
| `indent` | Indents each line with one tab for each block it is inside. A line starting with `}` sits one level out, a line opening two blocks (`if = { limit = {`) counts both, a run of comment lines moves as one, and lines inside a multi-line quoted string are left alone. | `validate_style.py` (`indent-depth`), `fix_styling.py --fix-indent` |
| `trailing_whitespace` | Removes spaces and tabs at the ends of lines, except inside a multi-line quoted string. | `fix_styling.py --trailing-whitespace-only` |
| `final_newline` | Ends each file with exactly one line break. | pre-commit's `end-of-file-fixer` |
| `line_endings` | Gives a file that mixes `LF` and `CR LF` the kind most of its lines use. MD converts every file to `LF`, but git checks files out with `CR LF` on Windows, so a file whose lines all end the same way is left alone. | pre-commit's `mixed-line-ending` |
| `blank_lines` | No more than one blank line in a row, and none at the start of a file, just after a `{` or just before a `}`. | `common_utils.py` (`join_groups`) |
| `blank_line_separators` | Now also one blank line between the decisions of a category and between technologies, as between focuses and between events. Drafted as `definition_separators`. | `standardize_decisions.py`, `standardize_technologies.py` |
| `normalise_spacing` | Now also one space between entries on a line: `a = 1<tab><tab>b = 2` becomes `a = 1 b = 2`. Drafted as `entry_spacing`. | `shared_utils.py` (`collapse_ws_outside_quotes`) |
| `split_definitions` | Puts each field of a definition written on one line on a line of its own: `my_tech = { research_cost = 1 start_year = 2000 }` takes four lines. `join_short_blocks` never joins a definition, so the two can't fight. | `standardize_ideas.py`, `standardize_technologies.py` |
| `join_short_blocks` | Now also joins a chain of blocks that each hold one entry, `bypass = { NOT = { has_government = democratic } }`, and a block of just `x` and `y`, `continuous_focus_position = { x = 50 y = 1200 }`, when the line fits `--max-width`. MD joins chains whatever their width. Drafted as `join_nested` and `join_positions`. | `shared_utils.py` (single-leaf chains), `standardize_focus_tree.py`, `standardize_technologies.py` |
| `field_order` | Now also orders military-industrial organisations and their traits, and a focus tree's `shortcut` and `inlay_window` blocks, with orders mined from vanilla and three large mods as the others were. | `standardize_mio.py`, `standardize_focus_tree.py` |

### Where hearty and MD's standardisers differ

hearty keeps its own behaviour in each case. Its orders were mined from vanilla and three large mods, which is a better authority for every mod but MD.

- **Field orders.** MD puts a focus's `ai_will_do` last and its `select_effect` after `completion_reward`; an event's `is_triggered_only` before `major` and `mean_time_to_happen` before `trigger`; and orders ideas and technologies differently again. It doesn't reorder decisions at all. hearty's orders follow vanilla.
- **Blank lines between groups of fields.** MD separates groups of fields (identity, position, cost, prerequisites, gates, effects, AI) with one blank line and puts none within a group. hearty leaves blank lines between fields where they are.
- **A focus's `ai_will_do = { base = 1 }`.** MD's focus standardiser adds it to every focus without one; hearty's `redundant_ai_will_do_base_1` removes it, since it is the game's default. A mod running both would never settle.
- **Lists one per line.** MD writes a technology's `categories` and `enable_equipments`, and the token lists of military-industrial organisations, one token per line once there are two. hearty's `join_short_blocks` joins them.
- **A technology's `path`.** MD writes `research_cost_coeff` before `leads_to_tech`; hearty writes them the other way round.

## 2. Extend the current lints

- **`missing_localisation`** now skips events with `hidden = yes`, whose title and description no one sees (as `validate_events.py` does), and checks more keys:
  - an idea's name (its `name` if it has one), but not those of `hidden_ideas` or the advisor slots, whose advisors are named by their characters (`validate_ideas.py --missing-name-loc`);
  - the name of a dynamic modifier with an `icon`: the game shows only those, and those without are left unnamed far more often (`validate_modifiers.py`, `dynamic-modifier-name-loc`);
  - opinion modifiers (`validate_localisation.py`, `missing-opinion-modifier-localisation`);
  - the keys of `custom_effect_tooltip` and of a `custom_trigger_tooltip`'s `tooltip` (`validate_localisation.py`, `undefined-custom-tooltip`);
  - a focus's `text`, which the game shows in place of its id, and shared and joint focuses, which it didn't read before.
- **`redundant_fields`** has two new entries: `enable = { always = yes }` in a dynamic modifier (`validate_modifiers.py`, `redundant-enable-gate`), and `picture` in an event with `hidden = yes` (`validate_events.py`, `hidden-event-picture`).
- **`descriptor.mod`:** `duplicate_replace_path` reports a `replace_path` given twice, which does nothing the first didn't (`validate_mod_descriptors.py`, `duplicate-replace-path`). `replace_path_mismatch` reports the `replace_path`s of `descriptor.mod` and of a launcher `.mod` file shipped beside it that differ, which changes which files load and the multiplayer checksum (`validate_mod_descriptors.py`).
- **Spelling**, from development.md's roadmap, is `loc_spelling` in [milestone 7](#7-localisation-files): a list of common misspellings, as MD's is (`validate_localisation.py`, `loc-typo-watchlist`), but one that holds only words misspelt in every sense, with no exemptions needed.

Three kinds of key were measured and not checked, since many are rightly missing:

- **Decisions and decision categories.** A category's `visible` often keeps it and its decisions from the player (the AI's, a debug one), often through a scripted trigger, so many have no localisation on purpose: MD has 263 missing even after skipping `is_ai`, `is_debug` and `always = no`.
- **A focus's `_desc`.** Kaiserreich leaves out 749 on purpose.
- **Technology categories** (`CAT_x_research`): vanilla has no localisation for 74 of its 134.

## 3. Single-file lints: script the game misreads

Script that parses but that the game ignores or reads otherwise, usually without a word in `error.log`. Each needs only the file, and reads only the blocks the game reads as triggers or runs as effects (the walk these lints share, which [milestone 6](#6-game-vocabulary) reuses). Where a rule overlaps `unknown_trigger` and `unknown_effect`, it keeps its own, more specific advice.

| Rule | Reports | MD |
| --- | --- | --- |
| `misnamed` | A trigger or effect under a name that isn't one, with the one meant: `is_at_war` (`has_war`), `stability > 0.5` (`has_stability`, and likewise `war_support`, `political_power`, `manpower`, the three experiences, `legitimacy` and `fuel`), `has_command_power` (`command_power`, and likewise `has_threat` and `has_surrender_progress`), `any_owned_controlled_state` and `every_owned_controlled_state`, `is_in_faction = GER` (`is_in_faction_with`), and an event fire written backwards, `event_country = x.1`. `--fix` renames those whose meaning is certain. Drafted as `misnamed_trigger` and the backwards half of `event_fire_form`. | `check_common_mistakes.py` (`_check_invalid_is_at_war`, `_check_wrong_stat_trigger`, `_check_every_owned_controlled_state`), `validate_decisions.py` (`bare-trigger-name`), `validate_events.py` (`malformed-event-fire`) |
| `limit_in_else` | `else = { limit = { ... } }`, which the game rejects; use `else_if`. | `check_common_mistakes.py` (`_check_else_with_limit`) |
| `bare_word` | A lone word where a trigger or effect belongs, `NOT = { my_trigger }` for `my_trigger = yes`, and a quoted string standing alone, usually what is left when a quote inside a quoted string ends it early. | `check_common_mistakes.py` (`_check_bare_statement_token`, `_check_log_nested_quote`) |
| `variable_comparison` | `check_variable = { x >= 5 }`: the short form takes only `=`, `<` and `>`, as the game's documentation lists. | `check_common_mistakes.py` (`_check_check_var_ge_le`) |
| `math_beside_value` | `set_variable = { var = x value = 5 add = 3 }`: the arithmetic belongs inside the value. | `validate_math_expressions.py` (`math-sibling-operator`) |
| `fraction_scale` | `has_stability` or `has_war_support` compared with a number over 1. | `check_common_mistakes.py` (main loop) |
| `stat_effect_magnitude` | `add_stability = 5`, `set_war_support = 10`: these take fractions. Literals only, not variables. | `check_common_mistakes.py` (`_check_stat_effect_magnitude`) |
| `clamp_bounds` | A `clamp_variable` or `clamp_temp_variable` whose literal `min` is above its `max`. | `validate_math_expressions.py` (`clamp-bounds`) |
| `effect_argument` | `max_iterations` in a `while_loop_effect` (not a field: the game stops loops after 1,000 iterations), and a `random_select_amount` that isn't a whole number. | `check_common_mistakes.py` (`_check_while_loop_max_iterations`, `_check_random_select_amount_literal`) |

Narrowed or left out from the draft:

- **`threat` in `fraction_scale`.** Vanilla compares `threat` with numbers over 1 in 64 places, against 154 at 1 or below, so which scale it takes is too contested to report.
- **An event fire without its `=`,** `country_event { id = x.1 }`. The game reads `key { ... }` as it reads `key = { ... }`.
- **`has_opinion_modifier = { ... }`** and **`set_cosmetic_tag = original_tag`.** The game's documentation doesn't say what either takes, and vanilla writes neither, so the claim that they fail couldn't be checked.
- **`add_to_faction` given a faction's name.** It takes a country, or a target such as `ROOT` or an event target, and a faction's name can't be told from an event target's in the file.

## 4. Single-file lints: dead and redundant logic

Script that runs but can't do what it says:

| Rule | Reports | MD |
| --- | --- | --- |
| `out_of_order` | A focus before the focus it is positioned relative to, in a file `--format` can't sort (its focuses depend on each other in a cycle, or a block doesn't start its own line): the game resolves `relative_position_id` in file order. From development.md's roadmap. | `validate_focus_tree.py` (`relative-position-forward-ref`) |
| `contradictory_and` | Two values of `tag`, `original_tag`, `has_government` or `has_country_leader_ideology` in one block whose triggers must all be true; wrap them in `OR`. Not inside `NOT`. | `check_common_mistakes.py` (`_check_mutually_exclusive_contradictions`) |
| `shadowed_branch` | An `else_if` whose `limit` implies an earlier branch's: the first match wins, so it never runs. | `check_common_mistakes.py` (`_check_shadowed_branches`) |
| `tautological_or` | `OR = { X = yes X = no }`, always true. | `check_common_mistakes.py` (`_check_tautological_or`) |
| `duplicate_condition` | A trigger written twice in one block of triggers, usually a copy-paste error that left out what was meant. Not in `count_triggers`, where it counts twice. Split from `tautological_or` and widened from `OR` to any block of triggers. | `validate_simplifications.py` (`_find_duplicate_or_clauses`) |
| `self_firing_event` | An event whose `immediate` fires itself with no delay, which loops until the game hangs. | rule in MD's `.claude/docs/bug-patterns.md`, untooled |
| `allowed_is_static` | A decision's or category's `allowed` checking what changes in play. `allowed` is checked once, at game start. | `check_common_mistakes.py` (`_check_decision_allowed_dynamic`), `validate_decisions.py` (`unsupported-decision-allowed-flag`) |
| `decision_field_kind` | A mission's fields (`timeout_effect`, `activation`, `selectable_mission`) on a plain decision, and `cancel_if_not_visible` with no `visible`. | `validate_decisions.py` |
| `construction_province` | `add_building_construction` with `province = { province = 1234 }`: the block takes a selector, not an id, so nothing is built. | `validate_building_guards.py` (`province-id-in-selector-block`) |
| `tooltip_hides_hidden` | A `hidden_trigger` directly inside `custom_trigger_tooltip`, which hides its triggers already. `--fix` unwraps it. | `check_common_mistakes.py` (`_check_hidden_trigger_in_ctt`) |
| `noop_effect` | `swap_ideas` whose `remove_idea` and `add_idea` are the same idea. | rule in MD's `.claude/docs/bug-patterns.md`, untooled |

Script that could be shorter, which `--fix` rewrites where the rewrite is certain:

| Rule | Reports | MD |
| --- | --- | --- |
| `single_condition_or` | `OR = { has_war = yes }`, which is just `has_war = yes`. `--fix` unwraps it. | `cleanup_or.py`, which MD runs as a fixer |
| `redundant_and` | `AND = { ... }` where AND is already implied. `--fix` unwraps it. | `cleanup_or.py` |
| `short_form` | `country_event = { id = x.1 }` for `country_event = x.1`, and `set_country_flag = { flag = x }` for `set_country_flag = x`, and the like. `--fix` shortens them. | `validate_events.py` (`event-call-long-form`), `validate_variables.py` (`flag-long-form`) |
| `exists_scope` | `GER = { exists = yes }` for `country_exists = GER`. `--fix` rewrites it. | `validate_simplifications.py` (`_find_scope_expansion`) |
| `redundant_this` | `THIS = { ... }`, which opens the scope it is in. `--fix` unwraps it. | `validate_simplifications.py` (`_find_this_wrappers`) |
| `mergeable_scopes` | Adjacent blocks of the same scope, `GER = { a } GER = { b }`, outside `OR`, `NOT`, `count_triggers` and the other blocks where each counts on its own. | `validate_simplifications.py` (`_find_mergeable`), `check_common_mistakes.py` (`_check_consecutive_scope_blocks`) |
| `random_list_to_random` | `random_list = { 30 = { effects } 70 = { } }` for `random = { chance = 30 effects }`. | `validate_simplifications.py` (`_find_two_bucket_random`) |
| `repeated_create_unit` | Identical adjacent `create_unit` blocks, for one with `count = N`. | `validate_simplifications.py` (`_find_count_collapsible`) |

Narrowed or left out from the draft:

- **Events before the event firing them**, the other half of `out_of_order` and an item of development.md's roadmap. The game resolves an event's id wherever in the file the event is, so the order changes nothing it does. `sort_events` orders a file's events where it can.
- **`shadowed_branch` for an `else_if` with the same body as the branch before it.** Both branches run as written; merging them is a matter of taste.
- **`tautological_or` for an `OR` listing a condition twice** moved to `duplicate_condition`.
- **`existence_contradiction`**, `NOT = { country_exists = X }` beside `X = { ... }`. Whether the scope fails depends on what it checks: flags and variables outlive the country, and no exemption could be made exact.
- **`hidden_event_options`**, a hidden event with several options. Vanilla writes hidden events whose options each have a `trigger` choosing one, so "only the first option runs" doesn't hold.
- **`duplicate_option_name`**, options of one event sharing a name. Vanilla gives the options of one event the same name when their triggers choose between them.
- **MD's heuristics and warnings**, which a mod would reasonably want to turn off: see [left out](#left-out).

## 5. Definition index and cross-file lints

**The index.** hearty now collects what each file defines and names in the same pass that formats and lints it. With the base game's folder (`--game-dir`), it also reads the game's defining files, less the folders the mod's `descriptor.mod` replaces with `replace_path` and the files the mod overrides with one at the same path. It holds:

- events, focuses (with shared and joint focuses), ideas, decisions, decision categories, and opinion, static and dynamic modifiers;
- scripted effects, triggers and localisation;
- characters (including those of `history/general` and `generate_character`), advisor tokens, buildings, ideologies and resources.

What it learned along the way:

- **Names compare in any case.** The game reads these names case-insensitively, and the corpus is full of names written in another case: vanilla fires `NSB_news.1`, defined as `nsb_news.1`. A name that matches only in another case is taken as defined. MD's plan to report such names apart doesn't hold for the names indexed so far.
- **Broken files are mended as the game mends them.** An unmatched `}` is skipped and an unclosed `{` closed at the end of the file, as the game reads them; a file still unreadable after that marks its kinds of definition unknown, so nothing it might define is reported missing. Without this, vanilla had 1,577 undefined ideas, all defined in files with a stray brace.
- **A name built at run time** (containing `[`, `$`, `@`, `?`, `:` or a space, or all digits) isn't checked.
- Without the base game, these lints don't run (but `duplicate_definition`, which needs only the mod), and the report says so.

| Rule | Reports | MD |
| --- | --- | --- |
| `undefined_event` | A fired event (short and block forms, and an on_action's `random_events`) that nothing defines. | `validate_events.py`, `validate_on_actions.py` |
| `undefined_focus` | A `prerequisite`, `mutually_exclusive`, `relative_position_id`, `has_completed_focus` or `complete_national_focus` naming no focus. | `validate_focus_tree.py` |
| `undefined_idea` | `has_idea`, `add_ideas`, `remove_ideas`, `swap_ideas` and the like naming no idea, counting characters' `idea_token`s. | `validate_ideas.py` (`undefined-idea-ref`) |
| `undefined_decision` | A decision, mission or decision category named by an effect or trigger, or a decisions file's category, that nothing defines ("Invalid Decision Category" in `error.log`). | `check_common_mistakes.py` (`_check_active_decision_defined`), `validate_decisions.py` |
| `undefined_modifier` | An opinion modifier, a static modifier (as relation modifiers name them, from `common/modifiers`) or a dynamic modifier that nothing defines. | `check_common_mistakes.py` (`_check_modifier_ref_defined`) |
| `duplicate_definition` | Two events with one id, and likewise focuses, ideas, decisions, decision categories, modifiers, scripted effects, triggers and localisation: only one takes effect. MD's README says it checks ideas, but it doesn't. | `validate_events.py`, `validate_focus_tree.py`, `validate_decisions.py` |

Still open, each needing more than the index reads now:

- **`unfired_event`**, from development.md's roadmap: an event with `is_triggered_only = yes` that nothing fires. Events are also fired from scripted GUIs, balance of power, history files and the game's own on_actions, which all need reading before "nothing fires it" is certain.
- **`undefined_sprite`**, from development.md's roadmap: a focus's `icon`, an idea's `picture`, a decision's `icon`, an event's `picture` or a `£name` in localisation that no sprite has. It needs `interface/*.gfx` read, from the mod, the game, `dlc/*/interface` and `integrated_dlc/*/interface`, and each kind's naming rule (MD's `sprite_index.py` lists them).
- **`undefined_category`** (technology categories, from `common/technology_tags/`) and **`undefined_trait`** (unit leader and advisor traits, and which kind of character each suits).
- **`focus_cycle`**: prerequisites forming a cycle across files, counting shared and joint focuses. The focus sort already finds cycles within a file.
- **`never_available`**, **`fired_but_polled`** and **`war_without_hint`**, which need everything that completes, unlocks or fires a focus, decision or event, as `unfired_event` does.
- **`country_tags`**, **`path_case`** and **`defines`**, which read files hearty doesn't yet: `common/country_tags/`, the paths of the game's files, and `common/defines/*.lua`. A check of `NOR = { ... }` belongs with `country_tags` (see [where MD's tooling is wrong](#where-mds-tooling-is-wrong)).
- **`scripted_effect_arguments`**, a scripted effect called with a block. That HOI4's scripted effects take no arguments couldn't be checked without running the game.
- **`undefined_flag`**: a flag checked but never set. Flags are named with `@ROOT` and other built names often enough that "never set" needs patterns, not names.

## 6. Game vocabulary

The game ships lists of its own script in `documentation/` in its folder: `triggers_documentation.md` (615 triggers in 1.20.1), `effects_documentation.md` (565 effects) and `loc_objects_documentation.md`. hearty reads them when it finds the game. Where a file is missing, names of its kind aren't looked up.

| Rule | Reports | MD |
| --- | --- | --- |
| `unknown_trigger`, `unknown_effect` | A key in a block of triggers or effects that is no trigger or effect: not in the documentation, not a scripted trigger or effect of the mod or the game, and not a character (a scope) or, among triggers, a building, ideology or resource. Control flow, scopes and each block's fields (an iterator's `limit` or `tooltip`, an option's `name`, a `random`'s `chance`) are hearty's to know. A comparison with `<` or `>`, which may be of a variable, isn't checked. This catches every misnamed trigger [milestone 3](#3-single-file-lints-script-the-game-misreads) lists and more: effects written among triggers, triggers among effects, and modifiers written as effects. | no single rule: MD has one check per name |
| `unknown_loc_command` | A command in square brackets in a localisation value, `[ROOT.GetNmae]`, whose name is neither a localisation object the game documents nor scripted localisation (`defined_text`). Only the name it ends with is looked up, since what comes before is a scope. A plain word in brackets (`[TODO]`, `[Redacted]`) may be text meant to be shown, so it isn't checked. Every language's files are read: translations are where commands renamed or removed are most often left behind. Drafted as `unknown_loc_object`. | `validate_scripted_localisation.py` (`loc-getter-spelling`) |

Still open:

- **`wrong_scope`**: a trigger or effect used in a scope it doesn't support. It needs scopes tracked through every iterator, tag, `PREV` and the rest.
- **`unknown_modifier`**: a modifier key the game doesn't know. The documentation lists 784 modifiers, but writes families with placeholders (`<Building>_max_level_terrain_limit`, `<Technology>_cost_factor`) and leaves out whole families the game builds (`fascism_drift`, `democratic_acceptance`, `infantry_attack_factor`, `production_speed_arms_factory_factor`). It would report valid modifiers until hearty knows every family and the databases behind them.
- **`unwritten_variable`**: a variable read but never written. Variables' names are built at run time (`@ROOT`, `^`, arrays, temporary variables) too often to check names alone.

## 7. Localisation files

hearty now formats and lints `localisation/**/*.yml` as a kind of file of its own, with rules separate from the script formatter's.

| Rule | Does or reports | Kind | MD |
| --- | --- | --- | --- |
| `byte_order_mark` | Starts each file with exactly one UTF-8 byte-order mark, which the game wants: every one of vanilla's English localisation files has one. Drafted as `loc_bom`. | format | `validate_localization_encoding.py --fix` |
| `loc_layout` | One space before each key, spaces for tabs in the indentation, and a space between a key's colon and its value: `key:"text"` becomes `key: "text"`. `trailing_whitespace`, `line_endings` and `final_newline` apply too. | format | `fix_loc_yaml.py` |
| `loc_header` | The first key line isn't `l_<language>:`, or names a language other than the file name's. | lint | `validate_localisation.py` (`missing-l_english-header`) |
| `loc_line` | A value with no closing quote, a key with no value, text after a value, or a line that isn't a key and a value. | lint | `fix_loc_yaml.py` (`missing_close_quote`), `validate_localisation.py` (`mangled-loc-line`) |
| `loc_colour_code` | A `§` followed by a space or by a colour neither the game nor the mod defines (from `textcolors` in their `interface/*.gfx`). | lint | `validate_localisation.py` (`color-syntax`) |
| `loc_bracket` | A `[` no `]` closes, or a `]` that closes no `[`. | lint | `validate_localisation.py` (`unpaired-brackets`) |
| `loc_placeholder` | A value that is nothing but a placeholder (`TODO`, `TBD`, `WIP`). | lint | `validate_localisation.py` (`loc-placeholder`) |
| `loc_spelling` | In English files, words from a list of common misspellings, and words that are never written twice in a row ("the the"). | lint | `validate_localisation.py` (`loc-typo-watchlist`, `loc-repeated-word`) |

Added since, though not one of MD's checks: `unused_localisation`, a key of the mod's localisation that nothing uses. A key counts as used if its name is written in the mod's other files, nested as `$KEY$`, built by the game from a name (`<focus>_desc`, `<TAG>_<ideology>_DEF`, `<TAG>_<equipment>_short`, `RULE_<rule>`, `WAR_NAME_<TAG>_<TAG>`) or matched by a name the mod builds as it runs (`[ROOT.GetTag]_x_tt`). A key the game defines too is an override, so the lint runs only with the game. Over the five benchmark mods it reports 963 to 7,152 keys each; every one of about 40 drawn at random from Millennium Dawn, Old World Blues and The Road to 56 and checked by hand was used nowhere, most often left by a removed or renamed event, focus or country.

Narrowed or left out from the draft:

- **Colours opened and never closed with `§!`.** Vanilla writes values that open a colour for the text after them, such as a lone `§R`.
- **Any word written twice.** Some words rightly come twice ("that that", "had had"); `loc_spelling` reports only words that never do.
- **From MD:** writing `key:` for `key:0` (vanilla writes `key:0` everywhere), replacing curly quotes with straight ones (it changes the text players see), and sorting each file into thirteen sections by what uses its keys.

## Left out

- **MD's heuristics and warnings**, which a mod would reasonably want to turn off, and which would make `--skip` part of every run rather than an exception:
  - `ai_weight_order`: a positive `add` after a `factor = 0` in AI weights, which some weights mean;
  - `unfiltered_targets`: a targeted decision with no `targets`, advice on speed rather than a mistake;
  - `unguarded_removal`: removing a modifier or building without checking it is there, which the game only logs;
  - `untooltipped_requirement`: a bare `check_variable` in `available`, a matter of presentation;
  - `array_without_removal`: an idea whose `on_add` adds to an array its `on_remove` doesn't remove from;
  - `unguarded_division`: dividing by a variable with nothing showing it isn't 0;
  - `multi_child_not`: `NOT = { A B }`, which the game reads one way and readers sometimes another;
  - `unused_definition`: scripted effects, triggers, ideas and the like nothing uses, which mods keep for later or for submods;
  - `fire_in_loop`: a `fire_only_once` or `major` event fired in an `every_*` loop;
  - `history_prerequisites`: a technology given in `history/` without the technologies leading to it, which the game allows;
  - a modifier of 0 in a block of modifiers, which does nothing but harm nothing;
  - a focus's empty `bypass` and `cancel`: whether an empty `bypass` bypasses the focus couldn't be checked without running the game.
- **MD's systems:** its money, debt and GDP, influence, power rankings, leader rotation, the arrays of bloc members it loops over, trade agreements, the yearly effect that schedules dated events, and its five ideology groups.
- **MD's house style:**
  - a log line opening every effect block, and the checks that each names its own focus, decision, option or idea (`fix_log_ids.py`, `fix_event_option_logs.py`);
  - `is_triggered_only = yes` on every event;
  - a root `factor` written as `base` in `ai_will_do` (vanilla writes `factor`);
  - names in `TAG_snake_case`, technology categories in `CAT_lowercase`, file names such as `NN_<system>_scripted_localisation.txt`;
  - no colour codes in focus titles;
  - no byte-order mark in `.txt` files (vanilla has one in 236 of its 2,234 `common/` files and 942 of its 2,058 `history/` files, and loads both kinds);
  - the history standardiser's fifteen commented sections;
  - one-space gaps before end-of-line comments, and `# ----` for `# ====`.
- **MD's tooling around its checks:** levels, exemption lists (`validation_config.json`) and running only on changed lines. hearty has `--skip` to turn a rule off for the whole mod and `--baseline` to report only what a change adds, but nothing narrower: its rules are few enough, and right often enough, to run on every file every time.
- **Balance:** caps on modifiers, starting inflation, political power taken by focuses.
- **Art:** DDS formats and mipmaps, meshes, unused textures, and art of the wrong shape for an event's window or a decision's icon. These need images read, and could be a group of their own later.
- **Interface:** `.gui` files and scripted GUIs. Another kind of file, for a later roadmap.
- **MD's Python and documentation-site checks.**

## Where MD's tooling is wrong

Found while reading MD's tools against the game's files, and worth knowing before porting:

- **`NOR = { ... }`.** MD reports it as a trigger that doesn't exist (`check_common_mistakes.py`, `_check_nor_block`), and in MD it isn't one, because MD renamed Norway's tag to `NRY`. In vanilla, `NOR` is Norway (`common/country_tags/00_countries.txt`), and 53 vanilla files open its scope with `NOR = {`. A port must report it only when the mod defines no `NOR` tag.
- **`NOT` with several triggers.** MD's documentation (`.claude/docs/scripting-edge-cases.md`) and `validate_simplifications.py` read `NOT = { A B }` as "neither"; two checks in `check_common_mistakes.py` read it as "not both", and report `NOT = { tag = USA tag = CHI }` as always true. `contradictory_and` leaves `NOT` out for this reason.
- **`TAG = { is_puppet = yes }` isn't `is_puppet_of = TAG`.** One says TAG is a puppet, the other that the current country is TAG's puppet, but `validate_simplifications.py` (`_FLAT_EQUIV`) suggests one for the other. MD's own `simplification-patterns.md` warns against exactly this.
- **An `AND` in `count_triggers` matters.** It groups triggers into one counted condition, but `cleanup_or.py` removes it as redundant. `redundant_and` leaves it.
- **Merging scopes under `NOT` changes its meaning.** `validate_simplifications.py` doesn't exclude `NOT` from its suggestions; `check_common_mistakes.py`'s version of the same check does, as `mergeable_scopes` does.
- **DLC guards are matched as words.** `check_common_mistakes.py` and `validate_dlc_guards.py` accept any `has_dlc` naming the DLC as a guard, so `NOT = { has_dlc = "By Blood Alone" }` counts as one.
- **`add_daily_mastery`'s `index`.** MD reports it as rejected by the game, but the game's effects documentation lists it.
- **Case in names.** MD would report a name matching a definition only in another case apart, as working on Windows and failing on Linux. The game compares event, idea, modifier and localisation command names in any case, and vanilla itself relies on it.
- **MD's documentation doesn't match its checks.** `tools/validation/README.md` lists checks for duplicate ideas and duplicate modifiers that don't exist, and calls several errors warnings.
