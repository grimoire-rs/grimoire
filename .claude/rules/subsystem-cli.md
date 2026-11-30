---
paths:
  - src/**
  - crates/**
---

# CLI Subsystem

Thin CLI shell built on clap. One file per subcommand under
`src/command/`. Structured output goes through a shared output trait so
plain-text and `--format json` render from one source.

## Design Rationale

Keep the CLI thin: argument parsing, a per-invocation context, and
delegation to operations. Business logic lives in plain modules so it is
testable without the CLI. A single context struct is initialized lazily
once per invocation — do not build clients/state that the command will not
use.

## Command Pattern

Every command follows the same flow:

1. **Parse + transform** — parse user references into typed identifiers
2. **Run the operation** — delegate to a domain function
3. **Build report data** — from the operation's return values, never from
   the raw CLI args alone
4. **Render** — emit via the shared output trait (plain or JSON)

## Output Layer Rules

- **Single table**: each plain renderer makes exactly one table call
- **Static headers**: use `&str` arrays, never `format!()` for headers
- **Typed enums**: status values are enums with `Display` + `Serialize`,
  not raw strings
- **Report actual results**: build data from operation return values
- **Preserve input order**: zip results with original identifiers

See `subsystem-cli-api.md` for the full output-layer contract and
`subsystem-cli-commands.md` for the command index.

## Configuration Forwarding

Any code that spawns a subprocess must apply the running process's parsed
configuration to the child environment through one dedicated function —
that function is the sole path that lands `GRIM_*` keys on a child env.
The parsed config is authoritative; never rely on ambient parent-shell
exports. Resolution-affecting flags (offline / remote / config / index)
propagate via env and must be documented in the env-var reference;
presentation flags (log-level / format / color) must NOT propagate.

## TUI Popups

`src/tui/theme.rs` owns every TUI colour; raw `ratatui::style::Color` is banned elsewhere by `clippy.toml` `disallowed-types` and the source-scan test `no_raw_colours_outside_theme`. Fixed themes are 13-slot `Palette`s built by `from_palette`; `theme::paint_canvas` post-passes the buffer so `Clear`ed popups keep the theme background.

Check every popup (`src/tui/`) for spacing, not just for content:

- **Padding**: text never touches a border — pad the `Block`
  (`Padding`), and count the padding in any width/height math.
- **Buttons**: center the button row between the borders.
- **No repetition**: the title must not restate the body. When the body
  already says what happens, use a generic title (`Confirm`).
- **Prove it** with a `TestBackend` buffer test, not the `RenderModel`
  alone — layout bugs only show in the drawn cells.

## TUI Failures

A failure goes through `report_failure` in `src/tui/app.rs`, never a bare `set_status`. `Origin::User` opens the error dialog; `Origin::Background` only marks the status line and never covers a user's error. The fix comes from `failure::notice_for` over `error::classify`, and `report_failure` derives the action itself (`fix_action`). A held fix is dropped on scope swap (`drop_error_fix`); `set_rows` drops a held `RetryFailed`, whose row indices it invalidates. No retry for a delete, after a force prompt, or for an anchor escape. `relock_only` is the TUI's `grim lock`.

## Quality Gate

During the review-fix loop, run `task rust:verify` — not the full
`task verify`. Full `task verify` is the final gate before commit.
