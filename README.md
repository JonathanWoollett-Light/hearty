# hearty

[![Crates.io Version](https://img.shields.io/crates/v/hearty)](https://crates.io/crates/hearty)
[![Deps.rs Crate Dependencies (latest)](https://img.shields.io/deps-rs/hearty/latest)](https://crates.io/crates/hearty/dependencies)
[![Crates.io Size](https://img.shields.io/crates/size/hearty)](https://crates.io/crates/hearty)
[![Website](https://img.shields.io/website?url=https%3A%2F%2Fjonathanwoollett-light.github.io%2Fhearty%2F)](https://jonathanwoollett-light.github.io/hearty/)

A formatter and linter for HOI4 mods.

<picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/JonathanWoollett-Light/hearty/HEAD/docs/charts/dark/hero.png"><img alt="hearty found 2,122,762 problems in five large Workshop mods, checking them all in 6.3 s and fixing them in 47 s" src="https://raw.githubusercontent.com/JonathanWoollett-Light/hearty/HEAD/docs/charts/light/hero.png"></picture>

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

### Only new problems on pull requests

A mod with problems it can't fix yet can still have each pull request judged by the problems it adds. `--write-baseline FILE` records the lint's findings, and `--baseline FILE` hides the findings it recorded, so only new ones are reported and fail the run. Findings are matched by rule, file and what they're about (a key, a field, the text at fault), not by line, so a finding stays hidden when lines are added above it, and one that occurs twice is matched twice: a third copy is new.

On a pull request, lint the commit it's based on to make the baseline, then lint the pull request against it. Save this as `.github/workflows/hearty.yml`:

```yaml
name: hearty

on:
  pull_request:

jobs:
  lint:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          # The base commit is needed too, not only the pull request's.
          fetch-depth: 0

      - name: Install hearty
        uses: baptiste0928/cargo-install@v3
        with:
          crate: hearty

      - name: Cache HOI4 data
        uses: actions/cache@v4
        with:
          path: .hearty-cache
          key: hoi4-version-cache

      - name: Lint the base commit
        env:
          BASE_SHA: ${{ github.event.pull_request.base.sha }}
        run: |
          git worktree add "$RUNNER_TEMP/base" "$BASE_SHA"
          hearty --lint --write-baseline "$RUNNER_TEMP/baseline.json" "$RUNNER_TEMP/base"

      - name: Lint only what the pull request adds
        run: hearty --lint --baseline "$RUNNER_TEMP/baseline.json"

      - name: Check formatting
        run: hearty --check
```

- The base commit is checked out outside the repository (in `$RUNNER_TEMP`), so the second lint doesn't read it as part of the mod.
- Both lints use the same hearty, so a newer hearty with new rules doesn't fail a pull request for problems that were already there.
- The lint of the pull request ends by saying how many problems it hid, and how many of the baseline's the pull request fixed.
- Formatting isn't baselined: `--check` reports every file that would change. A mod not yet formatted can run `hearty --format` once in a pull request of its own, or leave the last step out.
- If the mod is in a folder of the repository, give it to each command: `"$RUNNER_TEMP/base/my_mod"` for the base and `my_mod` for the pull request.

Instead of linting the base commit on every run, a repository can commit a baseline: run `hearty --lint --write-baseline .hearty-baseline.json`, commit the file, and lint with `hearty --lint --baseline .hearty-baseline.json` in CI. `hearty --lint --baseline .hearty-baseline.json --write-baseline .hearty-baseline.json` rewrites it once problems are fixed. This one also works on pushes, but the file has to be kept up to date by hand.

`--skip` turns rules off for a run, by the names the [rules site](https://jonathanwoollett-light.github.io/hearty/) gives them: `hearty --lint --check --skip unused_localisation field_order`.

## Usage

```text
Usage: hearty [OPTIONS] [PATH]

Arguments:
  [PATH]  Path to the mod directory. Defaults to the current directory [default: .]

Options:
      --all                    Check all languages
      --baseline <FILE>        Hide the lint's findings recorded in FILE by --write-baseline, so only new ones are reported and fail the run. A finding is matched by its rule, its file and what it is about, not its line
      --check                  Verify formatting without modifying files; exits non-zero on drift
      --fix                    Automatically fix lint findings that support it (e.g. remove fields set to their default value)
      --flamegraph <FILE>      Write an SVG flamegraph of where the run's time went to FILE: each frame's width is the time threads spent in that part (see --timings)
      --format                 Apply formatting across all supported file types
      --game-dir <DIR>         Hearts of Iron IV's folder. The lints count what the base game defines (localisation keys, events, ideas, scripted triggers, ...) as defined, since a mod may use it, and look triggers, effects and localisation commands up in its documentation. Defaults to HEARTY_GAME_DIR, else the game's folder in a Steam library; an empty value leaves the base game out, and with it the lints of names
      --lang <LANG>            Languages to check. May be repeated: --lang english --lang german. Defaults to english if neither --lang nor --all is given [possible values: brazilian_portuguese, chinese, english, french, german, japanese, korean, polish, russian, spanish]
      --lint                   Run linting checks. Enabled by default when no action flag is given
      --max-width <COLUMNS>    Maximum line width (tabs count as 4 columns). Formatting joins a short block onto one line only if the line fits, and rewraps comments of prose with a line wider than this [default: 100]
      --skip <RULE>...         Rules not to run, named as the rules site names them: lints and formatting rules. List several, or repeat it: --skip indent bare_word, --skip indent,bare_word or --skip indent --skip bare_word
      --timings                Print a breakdown of where the run's time went to stderr: for each part (action, file, formatter rule, parse, lint step), the time threads spent in it summed over threads, its calls and its share
      --write-baseline <FILE>  Record the lint's findings in FILE, for --baseline, and exit successfully whatever they are
  -h, --help                   Print help
```

When several actions are given they run in the order `--fix`, `--format`, `--check`, `--lint`, in one pass over the files on every core: each file is read once and written at most once. A file that can't be written is reported, isn't counted as fixed or formatted, and makes hearty exit with an error once everything else is done.

## Documentation

The [rules site](https://jonathanwoollett-light.github.io/hearty/) lists every formatting rule and lint, with examples:

- [**Formatting**](https://jonathanwoollett-light.github.io/hearty/#formatting): `--format` rewrites the `*.txt` files under `common/`, `events/` and `history/`, and the localisation files. It sorts focuses after their prerequisites and events after the events that fire them, puts the fields of focuses, decisions, events and other definitions in vanilla's order, joins short blocks onto one line, normalises spacing, rewraps prose comments wider than `--max-width`, and gives localisation files a byte order mark and vanilla's layout. `--check` makes no changes and exits non-zero if any file would change.
- [**Lints**](https://jonathanwoollett-light.github.io/hearty/#lints): `--lint` reports events, focuses, ideas and technologies without localisation, and localisation nothing uses; broken lines, colour codes, placeholders and misspellings in localisation files; duplicate keys and `replace_path`s and an outdated `supported_version` in `descriptor.mod`; script the game misreads, that can't do what it says or that could be shorter; events, focuses, ideas, decisions and modifiers that nothing defines, and definitions made twice; triggers, effects and localisation commands the game doesn't know; and redundant fields such as `fire_only_once = no`, which `--fix` removes.

[Development](docs/development.md) covers testing, profiling, benchmarking and the roadmap.

## Licence

hearty is licensed under MIT. The release binaries also contain its dependencies, under their own licences: among them [inferno](https://crates.io/crates/inferno), which draws `--flamegraph`'s SVG, is under CDDL-1.0, and its source is at <https://github.com/jonhoo/inferno>.
