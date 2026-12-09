// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! Post-parse application entry point.
//!
//! `main.rs` keeps clap parsing and the `EX_USAGE` (64) mapping; once a
//! [`Cli`] is parsed, all real work happens here: build the per-invocation
//! [`Context`], dispatch the subcommand, render the resulting report
//! through [`Printable`] honouring `--format`, and surface the typed
//! [`ExitCode`].

use std::io::Write;

use crate::cli::exit_code::ExitCode;
use crate::cli::options::OutputFormat;
use crate::cli::printer::{Printable, tag_stdout_pipe};
use crate::context::Context;
use crate::{Cli, Command};

/// Runs the parsed CLI and returns the exit code to surface.
///
/// # Errors
///
/// Returns any error a command produces; `main.rs` logs it with `{err:#}`
/// and classifies it into an exit code.
pub async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let format = cli.global.format;

    let Some(command) = cli.command else {
        // Bare `grim` prints help and exits successfully so backend
        // callers get a stable, zero-exit discovery path.
        use clap::CommandFactory;
        // Style this help identically to the `--help` path; without it the
        // bare-`grim` help would fall back to clap's default theme.
        let mut cmd = Cli::command()
            .color(crate::cli::color::choice())
            .styles(crate::cli::color::clap_styles());
        cmd.print_help()?;
        // Best-effort trailing newline: a closed stdout must not panic the
        // bare-`grim` discovery path.
        let _ = writeln!(std::io::stdout());
        return Ok(ExitCode::Success);
    };

    let ctx = Context::new(&cli.global);
    ctx.telemetry().start(&command);

    // `Printable` has generic methods (not object-safe), so render inside
    // each arm with the concrete report type rather than boxing.
    //
    // The dispatch runs in an async block so every early `?`/`return` inside
    // it ends up in `outcome`, which is then reported exactly once.
    let outcome: anyhow::Result<ExitCode> = async {
        Ok(match command {
            Command::Config(args) => {
                let (r, c) = crate::command::config::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Context(args) => {
                let (r, c) = crate::command::context::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Init(args) => {
                let (r, c) = crate::command::init::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Lock(args) => {
                let (r, c) = crate::command::lock::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Install(args) => {
                let (r, c) = crate::command::install::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Update(args) => {
                let (r, c) = crate::command::update::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Status(args) => {
                let (r, c) = crate::command::status::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Why(args) => {
                let (r, c) = crate::command::why::run(&ctx, &args)?;
                render(&r, format)?;
                c
            }
            Command::Build(args) => {
                let (r, c) = crate::command::build::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Release(args) => {
                let (r, c) = crate::command::release::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Publish(args) => {
                let (r, c) = crate::command::publish::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Add(args) => {
                let (r, c) = crate::command::add::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Remove(args) => {
                let (r, c) = crate::command::remove::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Uninstall(args) => {
                let (r, c) = crate::command::uninstall::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Search(args) => {
                let (r, c) = crate::command::search::run(&ctx, &args).await?;
                render(&r, format)?;
                // After the table so a terminal shows it below the rows it
                // describes. JSON consumers read `total` and their own offset;
                // the hint is for a person paging a plain table.
                if matches!(format, crate::cli::options::OutputFormat::Plain)
                    && let Some(hint) = r.page_hint()
                {
                    tracing::warn!("{hint}");
                }
                c
            }
            Command::Rate(args) => {
                let (r, c) = crate::command::rate::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Fetch(args) => {
                let (r, c) = crate::command::fetch::run(&ctx, &args, format).await?;
                render(&r, format)?;
                c
            }
            Command::Describe(args) => {
                let (r, c) = crate::command::describe::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Export(args) => {
                let (r, c) = crate::command::export::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            // `schema` prints a JSON Schema document, not a `Printable` report,
            // so it is wired directly like `tui` (subsystem-cli-api.md exemption).
            Command::Schema(args) => crate::command::schema::run(&args)?,
            // `completions` prints a shell completion script, not a `Printable`
            // report, so it is wired directly like `schema`.
            Command::Completions(args) => crate::command::completions::run(&args)?,
            Command::Login(args) => {
                let (r, c) = crate::command::login::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            Command::Logout(args) => {
                let (r, c) = crate::command::logout::run(&ctx, &args).await?;
                render(&r, format)?;
                c
            }
            // `tui` diverges into a full-screen session: it owns the terminal
            // and emits no structured report (exempt from `Printable`).
            Command::Tui(args) => crate::command::tui::run(&ctx, &args).await?,
            // `mcp` runs a long-lived STDIO server (stdout is the JSON-RPC
            // channel); it emits no structured report (exempt from `Printable`).
            // Scope is per tool call (adr_mcp_percall_scope_fetch_render.md):
            // reject the root-level scope flags loudly (64) instead of letting
            // them bind silently to a launch scope that no longer exists.
            Command::Mcp(args) => {
                if cli.global.global || cli.global.config.is_some() {
                    return Err(crate::command::config_usage(
                        "grim mcp does not take --global/--config; pass scope per tool call \
                     (global / config / workspace arguments)",
                    ));
                }
                crate::command::mcp::run(&ctx, &args).await?
            }
            Command::Hook(hook) => match hook.command {
                crate::command::hook::HookCommand::List(args) => {
                    let (r, c) = crate::command::hook::list::run(&ctx, &args).await?;
                    render(&r, format)?;
                    c
                }
                crate::command::hook::HookCommand::Allow(_) => {
                    return Err(crate::command::consent::moved("hook allow", "consent allow"));
                }
                crate::command::hook::HookCommand::Revoke(_) => {
                    return Err(crate::command::consent::moved("hook revoke", "consent revoke"));
                }
            },
            Command::Consent(consent) => match consent.command {
                crate::command::consent::ConsentCommand::Allow(args) => {
                    let (r, c) = crate::command::consent::allow::run(&ctx, &args).await?;
                    render(&r, format)?;
                    c
                }
                crate::command::consent::ConsentCommand::Revoke(args) => {
                    let (r, c) = crate::command::consent::revoke::run(&ctx, &args).await?;
                    render(&r, format)?;
                    c
                }
                crate::command::consent::ConsentCommand::List(_) => {
                    return Err(crate::command::consent::moved("consent list", "hook list"));
                }
            },
        })
    }
    .await;

    ctx.telemetry().finish(&outcome).await;
    outcome
}

/// Render `report` to stdout in the requested format.
///
/// The single seam where every dispatch arm's stdout write is tagged: a
/// `BrokenPipe` (the downstream reader closed the pipe, `grim … | head`)
/// becomes the [`StdoutPipeClosed`](crate::cli::printer::StdoutPipeClosed)
/// sentinel that `main.rs` maps to a silent exit 0; any other I/O fault
/// passes through unchanged for normal classification.
fn render<R: Printable>(report: &R, format: OutputFormat) -> anyhow::Result<()> {
    let mut out = std::io::stdout().lock();
    match format {
        OutputFormat::Plain => report.print_plain(&mut out),
        OutputFormat::Json => report.print_json(&mut out),
    }
    .and_then(|()| out.flush())
    .map_err(tag_stdout_pipe)
}
