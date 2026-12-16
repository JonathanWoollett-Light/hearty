# hearty

[![Crates.io Version](https://img.shields.io/crates/v/hearty)](https://crates.io/crates/hearty)
[![Deps.rs Crate Dependencies (latest)](https://img.shields.io/deps-rs/hearty/latest)](https://crates.io/crates/hearty/dependencies)
[![Crates.io Size](https://img.shields.io/crates/size/hearty)](https://crates.io/crates/hearty)

A formatter and linter for HOI4 mods.

<picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/JonathanWoollett-Light/hearty/HEAD/docs/charts/dark/hero.png"><img alt="hearty found 2,119,862 problems in five large Workshop mods, checking them all in 2.7 s and fixing them in 13 s" src="https://raw.githubusercontent.com/JonathanWoollett-Light/hearty/HEAD/docs/charts/light/hero.png"></picture>

## Installation

### Linux

```bash
curl -L https://github.com/JonathanWoollett-Light/hearty/releases/latest/download/hearty-x86_64-linux.tar.gz | tar xz
./hearty /path/to/mod
```

### Windows (PowerShell)

```powershell
Invoke-WebRequest https://github.com/JonathanWoollett-Light/hearty/releases/latest/download/hearty-x86_64-windows.zip -OutFile hearty.zip
Expand-Archive hearty.zip -DestinationPath .
.\hearty.exe "C:\path\to\mod"
```

### Source

```bash
cargo install hearty
hearty /path/to/mod
```

## GitHub Action

Can be used in a GitHub action with

```yaml
- name: Install hearty
  uses: baptiste0928/cargo-install@v3
  with:
    crate: hearty

- name: Cache HOI4 data
  uses: actions/cache@v4
  with:
    path: .hearty-cache
    key: hoi4-version-cache

- name: Check lints and formatting
  run: hearty --lint --check
```

### Skipping rules

`--skip` turns rules off for a run, by the names the [rules site](https://jonathanwoollett-light.github.io/hearty/) gives them: `hearty --lint --check --skip unused_localisation field_order`.

## Usage

```text
Usage: hearty [OPTIONS] [PATH]

Arguments:
  [PATH]  Path to the mod directory. Defaults to the current directory [default: .]

Options:
      --all                  Check all languages
      --check                Verify formatting without modifying files; exits non-zero on drift
      --fix                  Automatically fix lint findings that support it (e.g. remove fields set to their default value)
      --flamegraph <FILE>    Write an SVG flamegraph of where the run's time went to FILE: each frame's width is the time threads spent in that part (see --timings)
      --format               Apply formatting across all supported file types
      --game-dir <DIR>       Hearts of Iron IV's folder. The lints count what the base game defines (localisation keys, events, ideas, scripted triggers, ...) as defined, since a mod may use it, and look triggers, effects and localisation commands up in its documentation. Defaults to HEARTY_GAME_DIR, else the game's folder in a Steam library; an empty value leaves the base game out, and with it the lints of names
      --lang <LANG>          Languages to check. May be repeated: --lang english --lang german. Defaults to english if neither --lang nor --all is given [possible values: brazilian_portuguese, chinese, english, french, german, japanese, korean, polish, russian, spanish]
      --lint                 Run linting checks. Enabled by default when no action flag is given
      --max-width <COLUMNS>  Maximum line width (tabs count as 4 columns). Formatting joins a short block onto one line only if the line fits, and rewraps comments of prose with a line wider than this [default: 100]
      --skip <RULE>...       Rules not to run, named as the rules site names them: lints and formatting rules. List several, or repeat it: --skip indent bare_word, --skip indent,bare_word or --skip indent --skip bare_word
      --timings              Print a breakdown of where the run's time went to stderr: for each part (action, file, formatter rule, parse, lint step), the time threads spent in it summed over threads, its calls and its share
  -h, --help                 Print help
```

When several actions are given they run in the order `--fix`, `--format`, `--check`, `--lint`, in one pass over the files on every core: each file is read once and written at most once. A file that can't be written is reported, isn't counted as fixed or formatted, and makes hearty exit with an error once everything else is done.

## Documentation

The [rules site](https://jonathanwoollett-light.github.io/hearty/) lists every formatting rule and lint, with examples:

- [**Formatting**](https://jonathanwoollett-light.github.io/hearty/#formatting): `--format` rewrites the `*.txt` files under `common/`, `events/` and `history/`, and the localisation files. It sorts focuses after their prerequisites and events after the events that fire them, puts the fields of focuses, decisions, events and other definitions in vanilla's order, joins short blocks onto one line, normalises spacing, rewraps prose comments wider than `--max-width`, and gives localisation files a byte order mark and vanilla's layout. `--check` makes no changes and exits non-zero if any file would change.
- [**Lints**](https://jonathanwoollett-light.github.io/hearty/#lints): `--lint` reports events, focuses, ideas and technologies without localisation, and localisation nothing uses; broken lines, colour codes, placeholders and misspellings in localisation files; duplicate keys and `replace_path`s and an outdated `supported_version` in `descriptor.mod`; script the game misreads, that can't do what it says or that could be shorter; events, focuses, ideas, decisions and modifiers that nothing defines, and definitions made twice; triggers, effects and localisation commands the game doesn't know; and redundant fields such as `fire_only_once = no`, which `--fix` removes.

[Development](docs/development.md) covers testing, profiling, benchmarking and the roadmap.

## Licence

hearty is licensed under MIT. The release binaries also contain its dependencies, under their own licences: among them [inferno](https://crates.io/crates/inferno), which draws `--flamegraph`'s SVG, is under CDDL-1.0, and its source is at <https://github.com/jonhoo/inferno>.
