//! The true-code CLI.
//!
//! Three entry points, one engine:
//!
//! * `truecode` — the interactive TUI
//! * `truecode -p "…"` — headless, for scripts and CI
//! * `truecode models` / `config` — introspection, so the setup is never a guess
//!
//! The headless path exists from day one on purpose: a harness that only works
//! inside its own UI cannot be tested in CI, scripted, or driven by an editor.

mod extras;
mod headless;
mod hub;
mod labs_extra;
mod mcp_server;
mod pilot;
mod remote;
mod sha256;
mod update;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use tc_agent::approval::ApproveAll;
use tc_agent::{Agent, AgentSetup, Approver, DenyAll, PermissionMode, SessionLog};
use tc_config::Config;
use tc_core::SessionId;
use tc_tools::Ledger;
use tc_tools::{ToolContext, ToolSet};

/// Shown under `truecode --help`.
///
/// Examples earn their space here: the first question is always "what do I
/// actually type", and a flag list does not answer it.
const EXAMPLES: &str = "Examples:
  truecode                                 start a session (read-only)
  truecode --permission-mode write         let it edit files, with confirmation
  truecode --permission-mode full          let it run commands too
  truecode --learn                         ask me one question after each change
  truecode -p \"what does src/lib.rs do?\"   one question, answer on stdout

  truecode auth login openrouter           store a key (anthropic, openai, google, deepseek,
                                           openrouter, grok, ollama, llamacpp, lmstudio, custom)
  truecode themes                          list themes (12 built in, plus .truecode/themes)
  truecode doctor                          check the setup before anything else
  truecode verify                          run this project's build, tests and lint
  truecode undo                            revert the last change it made
  truecode constraints                     show the project rules in force
  truecode learn                           what you have been asked, and how it went
  truecode models llama                    find a model id (live, with OpenRouter)
  truecode update                          check whether a newer release exists
  truecode update --yes                    download, verify and install the newest release
  truecode about                           about true-code, the developer and licenses (--json)
  truecode init                            write a starter rule file for this project
  truecode mcp                             check the MCP servers and list their tools
  truecode mcp install filesystem          install an MCP preset into settings.json
  truecode hooks                           show the shell hooks this project runs
  truecode hooks add fmt --event PostToolUse --command 'cargo fmt' --matcher write_file
  truecode threads                         show persistent subagent thread trees
  truecode labs                            experimental features (off by default)
  truecode labs enable blood               opt in to a Labs feature
  truecode settings                        show layered settings.json and resolved config
  truecode deploy                          detect deployment providers (dry run)

  truecode setup                           guided first-time setup: provider, key, checks
  truecode help                            every command, slash command and key at a glance
  truecode skills                          list project skills (truecode skills <name> shows one)
  truecode plugins                         skills, commands, hooks and MCP servers in one overview
  truecode logs                            errors true-code recorded recently (--clear empties the log)
  truecode --continue                      resume the latest session (-c; --session <id>, --fork <id>)
  truecode sessions                        list saved sessions for this project
  truecode agents                          list subagents available to the model
  truecode permissions [ACTION RESOURCE]   show or test .truecode/permissions.toml rules
  truecode pilot \"scroll down\"          TrueCode Pilot local fast path, safety gate and modes
  truecode route \"fix my code\"          show the intent route, reason code and tool gate
  truecode route --corpus                  run the router regression corpus
  truecode memory add \"use cargo fmt\"   governed memory with scope, decay, forget and export
  truecode memory prompt                   show exactly what memory goes into the prompt
  truecode index src/lib.rs                deterministic symbols, tests, callers and git owners
  truecode fix --dry-run                   show the deterministic fix rulebook plan only
  truecode hub --port 8765                 local OpenAI-compatible endpoint on loopback
  truecode mcp-server                      read-only MCP server over stdio for editors
  truecode lsp [FILE]                      list local language servers or get diagnostics
  truecode context                         repository map and what the latest session sent
  truecode report [ID] [--format md|html|json] [--out FILE]   proof report
  truecode review [BASE]                   read-only review of the current diff
  truecode fix [--yes] [INSTRUCTION]       run checks, repair failures, retry (bounded)
  truecode --effort high                   more reasoning for this run (off, low, medium, high, ultra)

First run? `truecode setup` or `truecode doctor` tells you what is missing.";

/// Starter content for `.truecode/constraints.toml`.
const CONSTRAINTS_TEMPLATE: &str = r##"# Project rules for true-code.
#
# Checked mechanically before any change is applied, and restated to the model on
# every request. Uncomment what you actually want; everything here starts off.
#
# Keep the list short. Every rule costs context on every request, and a rule that
# fires on clean changes teaches people to click past it.
#
#   truecode constraints   # what is in force right now

# --- Checked automatically -------------------------------------------------
#
#   ->  forbid_added    a regex that must not appear in an ADDED line
#   ->  forbid_files    paths the change must not touch at all
#   ->  forbid_command  a regex a shell command must not match
#
#   ->  in_files / except_files narrow where forbid_added applies
#
# The lines below are real rules, commented out. Delete the leading "# " from the
# ones you want. Lines starting with "#   ->" are notes and stay commented.

# [[constraint]]
# description = "No unwrap() or expect() outside tests"
# forbid_added = '\.(unwrap|expect)\('
# in_files = ["**/src/**/*.rs"]
# except_files = ["**/tests/**"]

# [[constraint]]
# description = "No new dependencies without discussing it"
# forbid_added = '^\s*[a-z0-9_-]+\s*='
# in_files = ["**/Cargo.toml", "**/package.json"]

# [[constraint]]
# description = "Do not change CI as a side effect of another task"
# forbid_files = [".github/workflows/**"]

# [[constraint]]
# description = "Never publish or force-push from an agent session"
# forbid_command = 'npm publish|cargo publish|git push\s+.*--force'

# [[constraint]]
# description = "Do not edit generated files by hand"
# forbid_files = ["**/*.generated.*", "**/migrations/**"]

# --- Sent to the model, NOT checked ----------------------------------------
#
# For anything a regex cannot express. Labelled as unchecked everywhere, because
# a green tick nobody earned is worse than no tick.

# [[reminder]]
# text = "Comments explain why, not what."

# [[reminder]]
# text = "Say what you actually verified, and what you did not."

# [[reminder]]
# text = "Match the surrounding code; its conventions beat your preferences."
"##;

/// Command-line interface.
#[derive(Debug, Parser)]
#[command(
    name = "truecode",
    version,
    about = "An agentic coding harness that shows you what it did — and what it cost.",
    long_about = None,
    after_help = EXAMPLES,
    // `truecode help [topic]` is our own grouped guide; keep clap's flag-based
    // --help and free the subcommand name for it.
    disable_help_subcommand = true,
)]
#[allow(clippy::struct_excessive_bools)]
struct Cli {
    /// Run a single prompt without the TUI and print the answer to stdout.
    #[arg(short = 'p', long = "print", value_name = "PROMPT")]
    prompt: Option<String>,

    /// Override the configured model, e.g. `anthropic/claude-haiku-4-5`.
    #[arg(short, long, env = tc_config::ENV_MODEL)]
    model: Option<String>,

    /// Project directory. Defaults to the current working directory.
    #[arg(short = 'C', long, value_name = "DIR")]
    directory: Option<PathBuf>,

    /// What the agent may do: read-only, write, or full.
    ///
    /// `write` adds file creation and editing, `full` also allows shell commands.
    /// Every change is shown as a diff and confirmed before it is applied.
    /// Defaults to read-only for sessions and full for `truecode fix`.
    #[arg(long, value_name = "MODE", global = true)]
    permission_mode: Option<String>,

    /// Resume the most recent session for this project.
    #[arg(short = 'c', long = "continue", conflicts_with_all = ["session", "fork"])]
    continue_session: bool,

    /// Resume a saved session by id or unique id prefix.
    #[arg(long, value_name = "ID", conflicts_with = "fork")]
    session: Option<String>,

    /// Fork a saved session into a new session that continues from its history.
    #[arg(long, value_name = "ID")]
    fork: Option<String>,

    /// After a change, ask one question about it.
    ///
    /// Off by default. Heavy AI use measurably erodes understanding of your own
    /// codebase; this is the only lever that reliably works against that.
    #[arg(long)]
    learn: bool,

    /// Reasoning effort sent to the model: off, low, medium, high or ultra.
    ///
    /// Saved with `/effort` in the TUI; this flag overrides it for one run.
    #[arg(long, value_name = "LEVEL")]
    effort: Option<String>,

    /// Log what true-code is doing to stderr.
    ///
    /// The first thing to reach for when something fails and the message alone
    /// does not explain it. `RUST_LOG` still wins if it is set.
    #[arg(short = 'v', long, global = true)]
    verbose: bool,

    /// Approve every change without asking. Headless mode only.
    ///
    /// Without it, `-p` refuses changes, because there is nobody to ask.
    #[arg(long)]
    yes: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

/// Introspection subcommands.
#[derive(Debug, Subcommand)]
enum Command {
    /// List models. With a gateway provider this asks it for the live list.
    Models {
        /// Only show models whose id contains this.
        filter: Option<String>,
    },
    /// Show the resolved configuration and where it came from.
    Config,
    /// Revert the most recent change true-code made in this project.
    ///
    /// Reads the newest session log, so it works long after the session ended.
    Undo,
    /// Flight recorder: content-addressed snapshots, attempt comparison and replay.
    ///
    /// Actions: list (default), record <label>, show <id>, compare <a> <b>,
    /// restore <id>, replay <id>.
    Flight {
        /// list, record, show, compare, restore or replay.
        action: Option<String>,
        /// First id or label, depending on the action.
        a: Option<String>,
        /// Second id for `compare`.
        b: Option<String>,
    },
    /// Show the intent route, reason code and tool gate for a prompt.
    Route {
        /// Words to route.
        prompt: Vec<String>,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
        /// Check the built-in regression corpus instead of one prompt.
        #[arg(long)]
        corpus: bool,
    },
    /// Governed memory: list, add, forget, decay, export or show the prompt section.
    Memory {
        /// list (default), add, forget, decay, export or prompt.
        action: Option<String>,
        /// Text, query or arguments for the action.
        words: Vec<String>,
        /// Scope: project (default) or global.
        #[arg(long)]
        scope: Option<String>,
        /// Importance from 1 (low) to 5 (high); default 3.
        #[arg(long)]
        importance: Option<u8>,
        /// Export format: md (default) or json.
        #[arg(long)]
        format: Option<String>,
        /// Write an export to this file instead of stdout.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Deterministic code index: symbols, call graph, test mapping and git owners.
    Index {
        /// A file path to describe, or a symbol substring to search.
        query: Option<String>,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
        /// Rebuild the cached index before answering.
        #[arg(long)]
        rebuild: bool,
    },
    /// Local OpenAI-compatible HTTP endpoint on loopback for editors and tools.
    Hub {
        /// Loopback port (binds 127.0.0.1 only).
        #[arg(long, default_value_t = 8765)]
        port: u16,
        /// Require Authorization: Bearer <token> on /v1/* requests.
        #[arg(long, env = "TRUECODE_HUB_TOKEN")]
        token: Option<String>,
    },
    /// Read-only MCP server over stdio for editors.
    McpServer,
    /// Show the project rules and whether each one is checked automatically.
    Constraints,
    /// Check that the setup is complete and report anything missing.
    Doctor,
    /// Run this project's build, test and lint commands and report the results.
    ///
    /// What `unverified` in the proof panel tells you to reach for.
    Verify {
        /// Derive a minimal plan from changed files instead of running every check.
        #[arg(long)]
        changed: bool,
    },
    /// Show what you have been asked about, and how it went.
    Learn,
    /// Check for a newer release, or install it with --yes.
    Update {
        /// Download the newest release, verify its SHA-256 and replace this binary.
        ///
        /// Without it nothing is downloaded; the check only reports.
        #[arg(long)]
        yes: bool,
    },
    /// About true-code, the developer, licenses and updates.
    About {
        /// Print every fact as JSON, for scripts.
        #[arg(long)]
        json: bool,
    },
    /// List the available themes and show which one is active.
    Themes,
    /// Write a starter .truecode/constraints.toml for this project.
    Init,
    /// Show, test, add or remove shell hooks (TOML, settings.json and plugins).
    Hooks {
        /// list (default), test, add, install or remove.
        action: Option<String>,
        /// Hook name for add/install/remove.
        name: Option<String>,
        /// Event name, e.g. PreToolUse, PostToolUse or SessionStart.
        #[arg(long)]
        event: Option<String>,
        /// Shell command to run for add/install.
        #[arg(long = "command", value_name = "SHELL")]
        shell_command: Option<String>,
        /// Optional regex matched against the tool name.
        #[arg(long)]
        matcher: Option<String>,
        /// Timeout in seconds.
        #[arg(long)]
        timeout: Option<u64>,
        /// Install a reviewed hook template: format, secret-gate or notify-stop.
        #[arg(long)]
        template: Option<String>,
        /// Write to the per-device settings.json instead of the project.
        #[arg(long)]
        global: bool,
    },
    /// Check the configured MCP servers, list their tools, or manage servers.
    Mcp {
        /// check (default), list, presets, install, add, remove, enable or disable.
        action: Option<String>,
        /// Preset id or server name depending on the action.
        name: Option<String>,
        /// Executable for `add`.
        #[arg(long)]
        command: Option<String>,
        /// Argument for `add`; repeat for each argument.
        #[arg(long = "arg", allow_hyphen_values = true)]
        args: Vec<String>,
        /// Override the installed name for `install`.
        #[arg(long = "as")]
        rename: Option<String>,
        /// Write to the per-device settings.json instead of the project.
        #[arg(long)]
        global: bool,
    },
    /// Guided first-time setup: pick a provider, store a key and run the checks.
    Setup,
    /// Show the reference: commands, extensions, slash commands and keys.
    Help {
        /// A command or topic, e.g. `setup`, `mcp`, `security`.
        topic: Option<String>,
    },
    /// List skills, show one, or install/remove/scaffold a skill.
    Skills {
        /// Show the full instructions of this skill.
        show: Option<String>,
        /// Install a skill from a directory, .md file or git URL.
        #[arg(long)]
        install: Option<String>,
        /// Remove an installed skill by name.
        #[arg(long)]
        remove: Option<String>,
        /// Scaffold a new skill by name.
        #[arg(long)]
        init: Option<String>,
        /// Override the installed skill name (with --install).
        #[arg(long)]
        name: Option<String>,
        /// Lint skills (frontmatter, descriptions, includes, prompt preview).
        #[arg(long)]
        lint: bool,
        /// Install/remove/init in the per-device skills folder.
        #[arg(long)]
        global: bool,
    },
    /// List, install, remove, scaffold, enable or disable plugins.
    Plugins {
        /// Overview (default), list, install, remove, scaffold, enable or disable.
        action: Option<String>,
        /// Local folder or git URL for install.
        source: Option<String>,
        /// Plugin name for install/remove/scaffold/enable/disable.
        #[arg(long)]
        name: Option<String>,
        /// Use the per-device plugins folder.
        #[arg(long)]
        global: bool,
    },
    /// Experimental Labs features: list, enable/disable, manifest or run.
    Labs {
        /// list (default), enable, disable, manifest or run.
        action: Option<String>,
        /// Feature id, e.g. `blood`, `secret-gate` or `all` for enable/disable.
        id: Option<String>,
        /// Arguments for `run` / `manifest` (e.g. `run secret-gate staged`).
        args: Vec<String>,
        /// Read or write the per-device settings.json instead of the project.
        #[arg(long)]
        global: bool,
    },
    /// Show persistent subagent threads for this project.
    Threads {
        /// Session/root thread id; defaults to the newest registry.
        session: Option<String>,
        /// Print the raw registry JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show resolved settings layers and what they configure.
    Settings,
    /// Inspect the project's deployment providers and plan a deploy (dry run).
    Deploy {
        /// Provider id to select, e.g. vercel, netlify, fly, cloudflare, docker.
        provider: Option<String>,
        /// Render the shell command without deploying.
        #[arg(long)]
        dry_run: bool,
    },
    /// Show recorded errors, or clear the log with --clear.
    ///
    /// true-code appends provider, agent and CLI failures to a log file so they
    /// can be compared and used to improve the next release.
    Logs {
        /// Empty the log instead of printing it.
        #[arg(long)]
        clear: bool,
        /// How many of the newest entries to show.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Print entries as JSON lines, for scripts.
        #[arg(long)]
        json: bool,
    },
    /// Store, check or remove an API key.
    Auth {
        #[command(subcommand)]
        action: AuthAction,
    },
    /// List saved sessions for this project (newest first).
    Sessions,
    /// List the subagents available to the `subagent` tool.
    Agents,
    /// Show the project's ordered permission rules, or test one action/resource.
    Permissions {
        /// Action to test: read, edit, shell, fetch or subagent.
        action: Option<String>,
        /// Resource to test: a path, command line, URL or agent name.
        resource: Option<String>,
    },
    /// TrueCode Pilot: deterministic fast path, safety gate and local action ledger.
    Pilot {
        /// Mode: guide, assist, drive or dry-run.
        #[arg(long, default_value = "assist")]
        mode: String,
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
        /// Words to compile, or a subcommand: repl, replay <recipe.json>, modes.
        words: Vec<String>,
    },
    /// Show local language servers, or get diagnostics for one file.
    Lsp {
        /// File to ask the language server about; omit to list servers.
        path: Option<String>,
    },
    /// Show the repository map and what the latest session put into context.
    Context,
    /// Render a proof report for a session as Markdown, HTML or JSON.
    Report {
        /// Session id or unique prefix; defaults to the newest session.
        session: Option<String>,
        /// Output format: md, html or json.
        #[arg(long, default_value = "md")]
        format: String,
        /// Write to this file instead of stdout.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Review the current diff or a branch against a base without changing files.
    Review {
        /// Base ref (e.g. `main`) to review `<base>...HEAD`; omit for uncommitted changes.
        base: Option<String>,
    },
    /// Run project checks, feed failures to the agent and retry the repair.
    Fix {
        /// Optional extra instruction for the repair attempts.
        instruction: Option<String>,
        /// Approve changes without asking; required for headless repairs.
        #[arg(long)]
        yes: bool,
        /// Show the deterministic rulebook plan and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

/// Key management.
#[derive(Debug, Subcommand)]
enum AuthAction {
    /// Store a key for a provider in the system keyring.
    Login {
        /// Which provider: anthropic, openai or openrouter.
        provider: String,
    },
    /// Show which providers have a key, and where it came from.
    Status,
    /// Remove a provider's key from the system keyring.
    Logout {
        /// Which provider.
        provider: String,
    },
}

/// Runs the CLI. Both binaries are one line calling this.
///
/// A failing run is recorded in the error log before the error leaves, so a
/// problem seen once can be looked up later with `truecode logs`.
pub fn run() -> anyhow::Result<()> {
    let result = run_inner();
    if let Err(err) = &result {
        tc_config::errorlog::record(
            "cli",
            &format!("{err:#}"),
            serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }),
        );
    }
    result
}

#[allow(clippy::too_many_lines)]
fn run_inner() -> anyhow::Result<()> {
    let cli = Cli::parse();
    init_tracing(cli.verbose);

    let cwd = match cli.directory {
        Some(dir) => dir,
        None => std::env::current_dir().context("cannot determine the current directory")?,
    };

    let mut config = Config::load(&cwd)?;
    if let Some(model) = cli.model {
        config.model = model;
    }
    if let Some(raw) = cli.effort {
        config.effort = tc_config::Effort::parse(&raw).ok_or_else(|| {
            anyhow::anyhow!("unknown effort `{raw}` — use off, low, medium, high or ultra")
        })?;
    }

    match cli.command {
        Some(Command::Models { filter }) => print_models(&config, filter.as_deref())?,
        Some(Command::Config) => print_config(&config, &cwd),
        Some(Command::Undo) => println!("{}", undo_last(&cwd)?),
        Some(Command::Flight { action, a, b }) => {
            flight_command(&cwd, action.as_deref(), a.as_deref(), b.as_deref())?;
        }
        Some(Command::Route { prompt, json, corpus }) => {
            if !extras::route_command(&prompt.join(" "), json, corpus)? {
                std::process::exit(1);
            }
        }
        Some(Command::Memory { action, words, scope, importance, format, out }) => {
            extras::memory_command(
                &cwd,
                action.as_deref(),
                &words,
                scope.as_deref(),
                importance,
                format.as_deref(),
                out.as_deref(),
            )?;
        }
        Some(Command::Index { query, json, rebuild }) => {
            extras::index_command(&cwd, query.as_deref(), json, rebuild)?;
        }
        Some(Command::Constraints) => print_constraints(&cwd)?,
        Some(Command::Auth { action }) => auth(&action)?,
        Some(Command::Learn) => print_learning(&cwd)?,
        Some(Command::Update { yes }) => {
            update::run(yes)?;
        }
        Some(Command::About { json }) => print_about(json)?,
        Some(Command::Themes) => print_themes(&config, &cwd),
        Some(Command::Init) => init_project(&cwd)?,
        Some(Command::Hooks {
            action,
            name,
            event,
            shell_command,
            matcher,
            timeout,
            template,
            global,
        }) => {
            hooks_command(
                &cwd,
                action.as_deref(),
                name.as_deref(),
                event.as_deref(),
                shell_command.as_deref(),
                matcher.as_deref(),
                timeout,
                template.as_deref(),
                global,
            )?;
        }
        Some(Command::Mcp { action, name, command, args, rename, global }) => {
            if !mcp_command(
                &cwd,
                action.as_deref(),
                name.as_deref(),
                command.as_deref(),
                &args,
                rename.as_deref(),
                global,
            )? {
                std::process::exit(1);
            }
        }
        Some(Command::Setup) => {
            if !setup(&cwd)? {
                std::process::exit(1);
            }
        }
        Some(Command::Help { topic }) => print_help(topic.as_deref(), &cwd)?,
        Some(Command::Skills { show, install, remove, init, name, lint, global }) => {
            skills_command(
                &cwd,
                show.as_deref(),
                install.as_deref(),
                remove.as_deref(),
                init.as_deref(),
                name.as_deref(),
                lint,
                global,
            )?;
        }
        Some(Command::Plugins { action, source, name, global }) => {
            plugins_command(&cwd, action.as_deref(), source.as_deref(), name.as_deref(), global)?;
        }
        Some(Command::Labs { action, id, args, global }) => {
            labs_command(&cwd, action.as_deref(), id.as_deref(), &args, global)?;
        }
        Some(Command::Threads { session, json }) => {
            threads_command(&cwd, session.as_deref(), json)?;
        }
        Some(Command::Settings) => print_settings(&cwd),
        Some(Command::Deploy { provider, dry_run }) => {
            deploy_command(&cwd, provider.as_deref(), dry_run)?;
        }
        Some(Command::Logs { clear, limit, json }) => print_errors(clear, limit, json),
        Some(Command::Verify { changed }) => {
            let passed = if changed { verify_changed(&cwd)? } else { verify(&cwd)? };
            if !passed {
                std::process::exit(1);
            }
        }
        Some(Command::Doctor) => {
            if !doctor(&config, &cwd) {
                std::process::exit(1);
            }
        }
        Some(Command::Sessions) => print_sessions(&cwd),
        Some(Command::Agents) => println!("{}", tc_agent::subagents::describe(&cwd)),
        Some(Command::Permissions { action, resource }) => {
            permissions_command(&cwd, action.as_deref(), resource.as_deref())?;
        }
        Some(Command::Pilot { mode, json, words }) => pilot::run(&mode, json, &words)?,
        Some(Command::Lsp { path }) => lsp_command(&cwd, path.as_deref())?,
        Some(Command::Context) => print_context(&config, &cwd),
        Some(Command::Report { session, format, out }) => {
            report_command(&cwd, session.as_deref(), &format, out.as_deref())?;
        }
        Some(Command::Review { base }) => {
            let code = review_command(&config, &cwd, base)?;
            if code != 0 {
                std::process::exit(code);
            }
        }
        Some(Command::Fix { instruction, yes, dry_run }) => {
            let raw = cli.permission_mode.as_deref().unwrap_or("full");
            let mode = PermissionMode::parse(raw).ok_or_else(|| {
                anyhow::anyhow!("unknown permission mode `{raw}` — use read-only, write or full")
            })?;
            let code = fix_command(&config, &cwd, mode, instruction, cli.yes || yes, dry_run)?;
            if code != 0 {
                std::process::exit(code);
            }
        }
        Some(Command::Hub { port, token }) => {
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            runtime.block_on(hub::serve(
                hub::HubOptions { cwd: cwd.clone(), port, token },
                config.clone(),
            ))?;
        }
        Some(Command::McpServer) => {
            let server =
                mcp_server::McpServer::new(&cwd, config.clone()).map_err(anyhow::Error::msg)?;
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            runtime.block_on(server.serve())?;
        }
        None => {
            let raw_mode = cli.permission_mode.as_deref().unwrap_or("read-only");
            let mode = PermissionMode::parse(raw_mode).ok_or_else(|| {
                // Never fall back to a default here: guessing a permission level
                // from a typo is how an agent ends up with more access than the
                // user asked for.
                anyhow::anyhow!(
                    "unknown permission mode `{raw_mode}` — use read-only, write or full"
                )
            })?;

            if cli.yes && cli.prompt.is_none() {
                anyhow::bail!(
                    "--yes only applies to headless runs (-p); in the TUI you confirm each change"
                );
            }

            // A guard rail that stopped the run is not a crash, but it is also not
            // a success — scripts need to be able to tell the difference.
            if cli.learn && cli.prompt.is_some() {
                anyhow::bail!("--learn needs an interactive session; there is nobody to ask in -p");
            }

            let choice = SessionChoice {
                continue_session: cli.continue_session,
                session: cli.session,
                fork: cli.fork,
            };
            let code = start_session(&config, &cwd, mode, cli.prompt, cli.yes, cli.learn, &choice)?;
            if code != 0 {
                std::process::exit(code);
            }
        }
    }
    Ok(())
}

/// Which saved session a new run should continue from, if any.
#[derive(Debug, Clone, Default)]
struct SessionChoice {
    continue_session: bool,
    session: Option<String>,
    fork: Option<String>,
}

/// Starts either the headless run or the interactive TUI.
#[allow(clippy::too_many_lines)]
fn start_session(
    config: &Config,
    cwd: &Path,
    mode: PermissionMode,
    prompt: Option<String>,
    auto_approve: bool,
    teaching: bool,
    choice: &SessionChoice,
) -> anyhow::Result<i32> {
    // The first run should not dead-end on "set an environment variable". In an
    // interactive session we can just ask; headless has nobody to ask, so it
    // keeps the error.
    let mut config = config.clone();
    if config.api_key().is_err() && prompt.is_none() {
        first_run_setup(&mut config, cwd);
    }

    if config.labs.warn && !config.labs.enabled.is_empty() {
        eprintln!(
            "Labs enabled: {}. Labs features are experimental, may be unstable or unsafe, and \
             are not suitable for production-critical work. See docs/LABS.md.",
            config.labs.enabled.join(", ")
        );
    }
    let info = config.model_info()?;
    let api_key = config.api_key()?;

    let provider: Arc<dyn tc_providers::Provider> =
        Arc::from(tc_providers::provider_for(info, api_key));

    let mut tools = ToolSet::for_mode(mode);
    // Skills are only offered when the project has some: an empty index would
    // cost context on every request and teach the model nothing.
    let skills = tc_tools::SkillTool::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd));
    if !skills.is_empty() {
        tools.extend(vec![Box::new(skills)]);
    }
    extend_labs_tools(&mut tools, &config, mode);
    let instructions = tc_config::instructions::load(cwd);

    // A malformed permission file must stop the session instead of silently
    // behaving as if no rules existed.
    let _policy = tc_tools::Policy::load(cwd).map_err(anyhow::Error::msg)?;

    let redact = config.security.redact_secrets;
    let (log, history) = if let Some(source) = choice.fork.as_deref() {
        let dir = tc_agent::session_store::resolve(cwd, source).map_err(anyhow::Error::msg)?;
        let (log, history) =
            tc_agent::session_store::fork(cwd, &dir, redact).map_err(anyhow::Error::msg)?;
        eprintln!(
            "Forked session {} into {} ({} restored message(s)).",
            dir.file_name().and_then(|name| name.to_str()).unwrap_or("?"),
            log.id(),
            history.len()
        );
        (log, history)
    } else if let Some(id) = choice.session.as_deref() {
        let dir = tc_agent::session_store::resolve(cwd, id).map_err(anyhow::Error::msg)?;
        let history = tc_agent::session_store::load_history(&dir);
        eprintln!(
            "Resuming session {} ({} restored message(s)).",
            dir.file_name().and_then(|name| name.to_str()).unwrap_or("?"),
            history.len()
        );
        (SessionLog::reopen_with(&dir, redact), history)
    } else if choice.continue_session {
        let dir = tc_agent::session_store::latest_dir(cwd).map_err(anyhow::Error::msg)?;
        let history = tc_agent::session_store::load_history(&dir);
        eprintln!(
            "Continuing session {} ({} restored message(s)).",
            dir.file_name().and_then(|name| name.to_str()).unwrap_or("?"),
            history.len()
        );
        (SessionLog::reopen_with(&dir, redact), history)
    } else {
        (SessionLog::create_with(cwd, SessionId::new(), redact), Vec::new())
    };

    // Loaded before anything runs: a rule the user wrote down but that does not
    // compile must stop the session, not be silently skipped.
    let ledger = Ledger::load(cwd)?;
    let mcp_config = load_mcp_config(cwd)?;
    let mcp_firewall = if config.labs_enabled("mcp-firewall") {
        Some(tc_mcp::McpFirewall::load(cwd).map_err(|err| anyhow::anyhow!("{err}"))?)
    } else {
        None
    };
    // Loaded before the runtime starts: a command file that cannot be read is a
    // setup problem, and should say so rather than going missing from /help.
    let commands = tc_agent::commands::load(cwd)?;

    // One runtime for the whole session. MCP servers are child processes started
    // inside it, and they have to outlive the connect call — a runtime per entry
    // point would kill them the moment setup finished.
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(async move {
        let mcp = tc_mcp::connect_with_firewall(&mcp_config, mcp_firewall.as_ref()).await;
        for failure in &mcp.failures {
            // stderr, not the transcript: it is a setup problem, and a headless
            // run's stdout belongs to the answer.
            eprintln!("warning: {failure}");
        }
        if !mcp.tools.is_empty() {
            eprintln!(
                "{} tool(s) from {} MCP server(s). Each call is shown before it runs.",
                mcp.tools.len(),
                mcp.server_count()
            );
        }
        tools.extend(mcp.tools);

        if let Some(prompt) = prompt {
            // Nobody is watching a headless run, so the choice is between an explicit
            // opt-in and refusing. It is never "apply and hope".
            let approver: Arc<dyn Approver> =
                if auto_approve { Arc::new(ApproveAll) } else { Arc::new(DenyAll) };

            let setup = AgentSetup {
                provider,
                hooks: tc_agent::HookSet::load(cwd)?,
                tools,
                tool_ctx: ToolContext::new(cwd),
                ledger,
                log,
                approver,
                mode,
                teaching: false,
                profile: tc_agent::Profile::default(),
                instructions: instructions.text,
            };
            let mut agent = Agent::new(setup, &config);
            if !history.is_empty() {
                agent.restore_history(history);
            }
            return headless::run(agent, &prompt).await;
        }

        let (approver, approvals) = tc_tui::approver();
        let setup = AgentSetup {
            provider,
            hooks: tc_agent::HookSet::load(cwd)?,
            tools,
            tool_ctx: ToolContext::new(cwd),
            ledger,
            log,
            approver,
            mode,
            teaching,
            // What this person has met before, so the question can prefer something
            // they have struggled with rather than starting from nothing each time.
            profile: tc_agent::Profile::load(cwd)?,
            instructions: instructions.text,
        };
        let mut agent = Agent::new(setup, &config);
        if !history.is_empty() {
            agent.restore_history(history);
        }
        tc_tui::run(agent, &config, mode, approvals, commands, cwd).await.map(|()| 0)
    })
}

/// Builds an agent for the one-shot subcommands (`review`, `fix`).
fn simple_agent(
    config: &Config,
    cwd: &Path,
    mode: PermissionMode,
    auto_approve: bool,
    history: Vec<tc_core::Message>,
) -> anyhow::Result<Agent> {
    let _policy = tc_tools::Policy::load(cwd).map_err(anyhow::Error::msg)?;
    let info = config.model_info()?;
    let api_key = config.api_key()?;
    let provider: Arc<dyn tc_providers::Provider> =
        Arc::from(tc_providers::provider_for(info, api_key));
    let mut tools = ToolSet::for_mode(mode);
    let skills = tc_tools::SkillTool::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd));
    if !skills.is_empty() {
        tools.extend(vec![Box::new(skills)]);
    }
    extend_labs_tools(&mut tools, config, mode);
    let ledger = Ledger::load(cwd)?;
    let log = SessionLog::create_with(cwd, SessionId::new(), config.security.redact_secrets);
    let approver: Arc<dyn Approver> =
        if auto_approve { Arc::new(ApproveAll) } else { Arc::new(DenyAll) };
    let setup = AgentSetup {
        provider,
        hooks: tc_agent::HookSet::load(cwd)?,
        tools,
        tool_ctx: ToolContext::new(cwd),
        ledger,
        log,
        approver,
        mode,
        teaching: false,
        profile: tc_agent::Profile::default(),
        instructions: tc_config::instructions::load(cwd).text,
    };
    let mut agent = Agent::new(setup, config);
    if !history.is_empty() {
        agent.restore_history(history);
    }
    Ok(agent)
}

/// Shows the permission rules, or evaluates one action/resource pair.
fn permissions_command(
    cwd: &Path,
    action: Option<&str>,
    resource: Option<&str>,
) -> anyhow::Result<()> {
    let policy = tc_tools::Policy::load_with_settings(cwd).map_err(anyhow::Error::msg)?;
    match (action, resource) {
        (None, None) => println!("{}", policy.describe()),
        (Some(action), Some(resource)) => {
            let parsed = tc_tools::PermissionAction::parse(action).ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown action `{action}` — use read, edit, shell, fetch, subagent, git or deploy"
                )
            })?;
            let decision = policy.evaluate(parsed.label(), resource);
            println!("{} `{}` → {}", parsed.label(), resource, decision.describe());
        }
        _ => anyhow::bail!("usage: truecode permissions [ACTION RESOURCE]"),
    }
    Ok(())
}

/// Lists local language servers, or runs diagnostics for one file.
fn lsp_command(cwd: &Path, path: Option<&str>) -> anyhow::Result<()> {
    let Some(relative) = path else {
        println!("{}", tc_tools::lsp::describe_servers(cwd));
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let result = runtime.block_on(tc_tools::lsp::diagnose_in_workspace(
        cwd,
        relative,
        tc_tools::lsp::DEFAULT_TIMEOUT_MS,
    ));
    match result {
        Ok(Some(diagnostics)) => println!("{}", diagnostics.summary()),
        Ok(None) => println!(
            "No installed LSP server handles `{relative}`.\n\n{}",
            tc_tools::lsp::describe_servers(cwd)
        ),
        Err(err) => anyhow::bail!("{err}"),
    }
    Ok(())
}

/// Lists saved sessions for this project.
fn print_sessions(cwd: &Path) {
    let sessions = tc_agent::session_store::list(cwd);
    if sessions.is_empty() {
        println!(
            "No saved sessions yet. Sessions are written under .truecode/sessions as you work."
        );
        return;
    }
    println!("{:<10} {:<16} {:>4} {:>9}  {:<28} TITLE", "ID", "WHEN", "MSGS", "COST", "MODEL");
    for session in sessions {
        let when = chrono::DateTime::<chrono::Utc>::from(session.modified)
            .format("%Y-%m-%d %H:%M")
            .to_string();
        let short: String = session.id.chars().take(8).collect();
        println!(
            "{:<10} {:<16} {:>4} {:>9}  {:<28} {}",
            short,
            when,
            session.prompts,
            format!("${:.4}", session.cost_usd),
            clip_chars(&session.model, 28),
            clip_chars(&session.title, 60)
        );
    }
    println!(
        "\nResume: truecode --session <id>   Fork: truecode --fork <id>   Report: truecode report <id>"
    );
}

/// Shows the repository map and what the latest session put into context.
fn print_context(config: &Config, cwd: &Path) {
    let map = tc_tools::repomap::load_or_build(cwd, config.context.max_files);
    println!("Repository map — {} files, {} symbols", map.files.len(), map.symbol_count());
    println!(
        "Cache: {} ({} max files configured)",
        tc_tools::repomap::cache_path(cwd).display(),
        config.context.max_files
    );
    let summary = map.summary(6_000);
    if !summary.is_empty() {
        println!("\n{summary}");
    }

    match tc_agent::session_store::latest_dir(cwd) {
        Err(_) => println!("\nNo saved session yet: run a prompt first to see its context usage."),
        Ok(dir) => {
            let events = tc_agent::session_store::events_for(&dir);
            let mut model = String::from("unknown");
            let mut prompts = 0usize;
            let mut assistant = 0usize;
            let mut chars = 0usize;
            let mut tools = 0usize;
            let mut files: Vec<String> = Vec::new();
            let mut cost = 0.0_f64;
            for event in &events {
                match &event.kind {
                    tc_core::EventKind::SessionStarted { model: started, .. } => {
                        model.clone_from(started);
                    }
                    tc_core::EventKind::UserMessage { content } => {
                        prompts += 1;
                        chars += content.chars().count();
                    }
                    tc_core::EventKind::AssistantMessage { content } => {
                        assistant += 1;
                        chars += content.chars().count();
                    }
                    tc_core::EventKind::ToolCalled { input, .. } => {
                        tools += 1;
                        if let Some(path) = input.get("path").and_then(serde_json::Value::as_str)
                            && !files.iter().any(|known| known == path)
                        {
                            files.push(path.to_owned());
                        }
                    }
                    tc_core::EventKind::TurnCompleted { cost: turn, .. } => cost += turn.usd,
                    _ => {}
                }
            }
            let id = dir.file_name().and_then(|name| name.to_str()).unwrap_or("?");
            println!("\nLatest session {id}");
            println!("  model        {model}");
            println!("  messages     {prompts} user, {assistant} assistant ({tools} tool calls)");
            println!(
                "  text         ~{} tokens ({chars} characters; quote only, not exact)\n",
                chars / 4
            );
            println!("  cost         ${cost:.4}");
            if files.is_empty() {
                println!("  files        none referenced");
            } else {
                println!("  files        {}", files.join(", "));
            }
        }
    }
}

/// Renders a proof report for a session.
fn report_command(
    cwd: &Path,
    session: Option<&str>,
    format: &str,
    out: Option<&Path>,
) -> anyhow::Result<()> {
    let format = tc_agent::ReportFormat::parse(format).ok_or_else(|| {
        anyhow::anyhow!("unknown report format `{format}` — use md, html or json")
    })?;
    let rendered = tc_agent::report::render(cwd, session, format).map_err(anyhow::Error::msg)?;
    if let Some(path) = out {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &rendered)?;
        println!("Report written to {}", path.display());
    } else {
        print!("{rendered}");
        if !rendered.ends_with('\n') {
            println!();
        }
    }
    Ok(())
}

/// Runs `truecode review`.
fn review_command(config: &Config, cwd: &Path, base: Option<String>) -> anyhow::Result<i32> {
    let agent = simple_agent(config, cwd, PermissionMode::ReadOnly, false, Vec::new())?;
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(headless::review(agent, base))
}

/// Runs `truecode fix`.
fn fix_command(
    config: &Config,
    cwd: &Path,
    mode: PermissionMode,
    instruction: Option<String>,
    auto_approve: bool,
    dry_run: bool,
) -> anyhow::Result<i32> {
    use extras::FixPrep;
    match extras::prepare_fix(cwd, dry_run, auto_approve)? {
        FixPrep::Clean => {
            println!("All project checks already pass. No model needed.");
            Ok(0)
        }
        FixPrep::DryRun(plan) => {
            print!("{}", plan.render());
            Ok(0)
        }
        FixPrep::NeedsApproval(plan) => {
            print!("{}", plan.render());
            println!(
                "Deterministic fixers change files. Re-run with --yes to apply them without a model."
            );
            Ok(1)
        }
        FixPrep::Applied(outcome) if outcome.checks_passed => {
            for result in &outcome.applied {
                println!("  {} `{}`", if result.passed { "ok" } else { "FAIL" }, result.command);
            }
            println!(
                "Fixed deterministically by the fix rulebook ({} step(s)); all project checks pass. No model call was needed.",
                outcome.applied.len()
            );
            Ok(0)
        }
        FixPrep::Applied(outcome) => {
            if !outcome.applied.is_empty() {
                eprintln!(
                    "Rulebook applied {} deterministic step(s); checks still fail, asking the model.",
                    outcome.applied.len()
                );
            }
            for item in &outcome.plan.unmatched {
                eprintln!("Rulebook: `{}` — {}", item.check, item.reason);
            }
            for failed in &outcome.residual {
                eprintln!("Still failing: `{}` (exit {})", failed.command, failed.exit_code);
            }
            let agent = simple_agent(config, cwd, mode, auto_approve, Vec::new())?;
            let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            runtime.block_on(headless::fix(agent, instruction))
        }
    }
}

/// Manages flight-recorder attempts.
fn flight_command(
    cwd: &Path,
    action: Option<&str>,
    a: Option<&str>,
    b: Option<&str>,
) -> anyhow::Result<()> {
    use tc_agent::flight::FlightRecorder;
    let recorder = FlightRecorder::new(cwd);
    let parse_id = |raw: &str| -> anyhow::Result<u32> {
        raw.trim()
            .parse::<u32>()
            .map_err(|_| anyhow::anyhow!("flight attempt id must be a number, got `{raw}`"))
    };
    match action.unwrap_or("list") {
        "list" => print!("{}", recorder.render_attempts()),
        "record" => {
            let label = a.unwrap_or("attempt");
            let changed = tc_tools::labs::changed_files(cwd).unwrap_or_default();
            if changed.is_empty() {
                anyhow::bail!("no changed files to snapshot; make a change or commit first");
            }
            let attempt =
                recorder.record_attempt(label, &changed, &[]).map_err(anyhow::Error::msg)?;
            println!(
                "Recorded flight attempt #{} (`{}`): {} file(s).",
                attempt.id,
                attempt.label,
                attempt.files.len()
            );
        }
        "show" => {
            let id =
                parse_id(a.ok_or_else(|| anyhow::anyhow!("usage: truecode flight show <id>"))?)?;
            let attempt = recorder.attempt(id).map_err(anyhow::Error::msg)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&attempt).context("cannot encode attempt")?
            );
        }
        "compare" => {
            let left = parse_id(
                a.ok_or_else(|| anyhow::anyhow!("usage: truecode flight compare <a> <b>"))?,
            )?;
            let right = parse_id(
                b.ok_or_else(|| anyhow::anyhow!("usage: truecode flight compare <a> <b>"))?,
            )?;
            print!("{}", recorder.compare_attempts(left, right).map_err(anyhow::Error::msg)?);
        }
        "restore" => {
            let id =
                parse_id(a.ok_or_else(|| anyhow::anyhow!("usage: truecode flight restore <id>"))?)?;
            println!("{}", recorder.restore_attempt(id).map_err(anyhow::Error::msg)?);
        }
        "replay" => {
            let id =
                parse_id(a.ok_or_else(|| anyhow::anyhow!("usage: truecode flight replay <id>"))?)?;
            print!("{}", recorder.replay_plan(id).map_err(anyhow::Error::msg)?);
        }
        other => anyhow::bail!(
            "unknown flight action `{other}` — use list, record, show, compare, restore or replay"
        ),
    }
    Ok(())
}

/// Reverts the most recent change recorded in this project.
///
/// Deliberately available without starting a session: the moment you want undo is
/// usually after you have closed the terminal and noticed something.
fn undo_last(cwd: &Path) -> anyhow::Result<String> {
    let session_dir = tc_agent::checkpoint::newest_session(cwd)?;
    let events = session_dir.join("events.jsonl");

    let Some(entry) = tc_agent::checkpoint::last_undoable(&events)? else {
        return Err(tc_agent::UndoError::NothingToUndo.into());
    };

    tc_agent::checkpoint::restore(&session_dir, cwd, &entry)?;

    // Recorded in the same log, so a second `undo` walks one step further back
    // rather than repeating itself.
    let mut log = SessionLog::reopen(&session_dir);
    log.append(tc_core::EventKind::Reverted {
        path: entry.path.clone(),
        checkpoint_seq: entry.seq,
    });

    Ok(match entry.backup {
        Some(_) => format!("Reverted {}.", entry.path),
        None => format!("Removed {}, which true-code had created.", entry.path),
    })
}

/// Offers the setup screen when no key is configured.
///
/// Switches the session to whatever provider was chosen and writes that choice to
/// the project config, so the next run needs no flags. Choosing a provider and
/// then being told the configured model belongs to a different one is a dead end
/// for exactly the person this screen exists for.
fn first_run_setup(config: &mut Config, cwd: &Path) {
    // The setup screen uses the same palette as the session that follows.
    let _ = tc_tui::theme::apply(&config.theme, cwd);

    // A failure to *draw the setup screen* is not the problem to report; the
    // missing key is, and the caller raises it.
    let Ok(Some(chosen)) = tc_tui::setup::run(tc_config::catalog::VENDORS) else {
        return;
    };

    // Local servers and custom endpoints need no key. Storing an empty string
    // would make the next run think a key exists.
    if !chosen.key.is_empty()
        && let Err(err) = tc_config::secrets::store(chosen.vendor, &chosen.key)
    {
        // A headless Linux box with no keyring, usually. The key still works for
        // this session, so use it and say so.
        eprintln!("Could not save the key ({err}). Using it for this session only.");
    }

    // Only replace the model when the old one belongs to a different provider.
    // Someone who already set `model` for this provider chose it on purpose.
    if config.provider != chosen.vendor.id {
        chosen.vendor.default_model.clone_into(&mut config.model);
    }
    chosen.vendor.id.clone_into(&mut config.provider);

    match tc_config::remember_provider(cwd, &config.provider, &config.model) {
        Ok(()) => println!(
            "Saved. Using {} with {} — change it in .truecode/config.toml or with --model.",
            chosen.vendor.name, config.model
        ),
        Err(err) => eprintln!(
            "Using {} for this session, but the choice could not be saved ({err}).",
            chosen.vendor.name
        ),
    }
}

/// Writes a starter rule file.
///
/// Every rule in it is commented out. A template that arrives switched on would
/// fire on the user's first change for reasons they never chose, which is how a
/// feature gets deleted rather than understood.
fn init_project(cwd: &Path) -> anyhow::Result<()> {
    let path = cwd.join(".truecode").join("constraints.toml");

    if path.exists() {
        anyhow::bail!("{} already exists — edit it rather than overwriting it", path.display());
    }
    std::fs::create_dir_all(path.parent().unwrap_or(cwd))?;
    std::fs::write(&path, CONSTRAINTS_TEMPLATE)?;

    println!("Wrote {}", path.display());
    println!("Every rule is commented out. Uncomment the ones you mean, then:");
    println!("  truecode constraints");
    Ok(())
}

/// Prints the learning profile.
///
/// No score and no streak, on purpose: gamification measurably lowered both
/// intrinsic motivation and exam performance. Counts and a nudge, nothing more.
fn print_learning(cwd: &Path) -> anyhow::Result<()> {
    let profile = tc_agent::Profile::load(cwd)?;

    if profile.concepts.is_empty() {
        println!(
            "Nothing recorded yet. Run `truecode --learn` and it will ask one question \
             after each change it makes."
        );
        return Ok(());
    }

    println!("{:<28} {:>6} {:>8}", "CONCEPT", "ASKED", "RIGHT");
    for (concept, record) in &profile.concepts {
        println!("{concept:<28} {:>6} {:>8}", record.seen, record.correct);
    }

    let weak = profile.weak_spots();
    if !weak.is_empty() {
        let names: Vec<&str> = weak.iter().map(|(name, _)| *name).collect();
        println!(
            "
Worth coming back to: {}",
            names.join(", ")
        );
    }
    Ok(())
}

/// Stores, reports on, or removes API keys.
fn auth(action: &AuthAction) -> anyhow::Result<()> {
    match action {
        AuthAction::Status => {
            println!("{:<16} {:<16} {:<20} SET IT WITH", "PROVIDER", "KEY", "DEFAULT MODEL");
            for vendor in tc_config::catalog::VENDORS {
                let found = tc_config::secrets::source_for(vendor).map_or_else(
                    || {
                        if vendor.key_required { "—".to_owned() } else { "not needed".to_owned() }
                    },
                    |source| source.label().to_owned(),
                );
                let setup = if vendor.key_required {
                    format!("truecode auth login {}", vendor.id)
                } else {
                    "no key needed".to_owned()
                };
                println!(
                    "{:<16} {:<16} {:<20} {}",
                    vendor.name, found, vendor.default_model, setup
                );
            }
            println!(
                "\nAn environment variable always wins over the keyring. Local servers and a custom endpoint work without a key."
            );
        }

        AuthAction::Login { provider } => {
            let vendor = resolve_vendor(provider)?;

            println!("Get a key at {}", vendor.signup_url);
            // Read without echo: a key pasted into a terminal otherwise lands in
            // the scrollback and, on most shells, in the history file.
            let key = rpassword::prompt_password(format!("{} API key: ", vendor.name))?;

            if key.trim().is_empty() {
                anyhow::bail!("nothing entered — no key was stored");
            }
            tc_config::secrets::store(vendor, key.trim())?;

            println!("Stored in the system keyring.");
            if std::env::var(vendor.api_key_env).is_ok() {
                // Saying nothing here would leave someone debugging why their new
                // key had no effect. The variable name is not printed: CodeQL
                // flags environment-variable names in log output as sensitive,
                // and the hint says everything the person needs to act on it.
                println!(
                    "Note: an environment variable for {} is also set and takes precedence.",
                    vendor.name
                );
            }
        }

        AuthAction::Logout { provider } => {
            let vendor = resolve_vendor(provider)?;
            tc_config::secrets::forget(vendor)?;
            println!("Removed {} from the system keyring.", vendor.name);
        }
    }
    Ok(())
}

/// Resolves a provider name, listing the alternatives when it is wrong.
fn resolve_vendor(provider: &str) -> anyhow::Result<&'static tc_config::Vendor> {
    tc_config::vendor(provider).ok_or_else(|| {
        let known: Vec<&str> = tc_config::catalog::VENDORS.iter().map(|v| v.id).collect();
        anyhow::anyhow!("unknown provider `{provider}` — try one of: {}", known.join(", "))
    })
}

/// Runs the project's own verification commands.
///
/// The commands come from the project's shape, not from configuration, so this
/// works the first time in a repository true-code has never seen.
///
/// Returns whether everything passed, so it is usable as a CI step.
fn verify(cwd: &Path) -> anyhow::Result<bool> {
    let Some(profile) = tc_tools::verify::detect(cwd) else {
        anyhow::bail!(
            "no recognised project in {} — expected one of Cargo.toml, go.mod,              pyproject.toml or package.json",
            cwd.display()
        );
    };

    println!(
        "{} project — running {} checks
",
        profile.name,
        profile.checks.len()
    );
    let mut all_passed = true;

    for check in profile.checks {
        println!("$ {}", check.command);

        // Inherited stdio: a test suite's own output is what the user wants to
        // read, and capturing it to re-print would only delay and mangle it.
        let status = if cfg!(windows) {
            std::process::Command::new("cmd").arg("/C").arg(check.command).current_dir(cwd).status()
        } else {
            std::process::Command::new("sh").arg("-c").arg(check.command).current_dir(cwd).status()
        };

        match status {
            Ok(status) if status.success() => println!(
                "  ok    {}
",
                check.kind.label()
            ),
            Ok(status) => {
                println!(
                    "  FAIL  {} (exit {})
",
                    check.kind.label(),
                    status.code().unwrap_or(-1)
                );
                all_passed = false;
            }
            Err(err) => {
                println!(
                    "  FAIL  could not run: {err}
"
                );
                all_passed = false;
            }
        }
    }

    println!("{}", if all_passed { "All checks passed." } else { "Some checks failed." });
    Ok(all_passed)
}

/// Runs a minimal check plan derived from changed files.
fn verify_changed(cwd: &Path) -> anyhow::Result<bool> {
    let changed = tc_tools::labs::changed_files(cwd).unwrap_or_default();
    let plan = tc_tools::verify::plan_checks(cwd, &changed).map_err(anyhow::Error::msg)?;
    println!("{}", plan.render());
    let mut all_passed = true;
    for check in plan.checks {
        println!("$ {}", check.command);
        let status = if cfg!(windows) {
            std::process::Command::new("cmd")
                .arg("/C")
                .arg(&check.command)
                .current_dir(cwd)
                .status()
        } else {
            std::process::Command::new("sh").arg("-c").arg(&check.command).current_dir(cwd).status()
        };
        match status {
            Ok(status) if status.success() => {
                println!("  ok    {}\n", check.kind.label());
            }
            Ok(status) => {
                println!("  FAIL  {} (exit {})\n", check.kind.label(), status.code().unwrap_or(-1));
                all_passed = false;
            }
            Err(err) => {
                println!("  FAIL  could not run: {err}\n");
                all_passed = false;
            }
        }
    }
    println!("{}", if all_passed { "All checks passed." } else { "Some checks failed." });
    Ok(all_passed)
}

/// Checks the setup and reports what is missing.
///
/// Returns whether everything needed to start a session is in place. A first run
/// fails for one of about four reasons, and guessing which one from a stack trace
/// is a bad first impression.
#[allow(clippy::too_many_lines)]
fn doctor(config: &Config, cwd: &Path) -> bool {
    let mut ready = true;

    println!(
        "truecode {}
",
        env!("CARGO_PKG_VERSION")
    );

    let mut check = |label: &str, outcome: Result<String, String>| match outcome {
        Ok(detail) => println!("  ok    {label:<18} {detail}"),
        Err(problem) => {
            println!("  FAIL  {label:<18} {problem}");
            ready = false;
        }
    };

    check(
        "provider",
        config.vendor().map(|vendor| vendor.name.to_owned()).map_err(|err| {
            format!(
                "{err}
        set `provider` in .truecode/config.toml"
            )
        }),
    );

    check(
        "model",
        config
            .model_info()
            .map(|info| match info.price {
                Some(_) => format!("{} ({} token context)", info.id, info.context_window),
                // A passthrough provider accepts any id, so resolving proves
                // nothing about whether the model exists. Saying so here is the
                // difference between a clear failure now and a 404 mid-session.
                None => format!("{} (not in the local catalogue — unverified)", info.id),
            })
            .map_err(|err| {
                format!(
                    "{err}
        find one: truecode models <search>"
                )
            }),
    );

    check(
        "api key",
        config.vendor().map_err(|err| err.to_string()).and_then(|vendor| {
            let found = config
                .api_key_env
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map_or_else(
                    || tc_config::secrets::find(vendor),
                    |name| tc_config::secrets::find_with_env(vendor, name),
                );
            match found {
                Some((_, source)) => Ok(format!("found in the {}", source.label())),
                None if vendor.key_required => {
                    Err(tc_config::secrets::key_for(vendor).expect_err("missing").to_string())
                }
                // The environment variable names live in docs/INSTALL.md, so this
                // line need not echo a name that could have come from the config.
                None => Ok(if vendor.local {
                    "not needed (local)".to_owned()
                } else {
                    "not needed (optional key)".to_owned()
                }),
            }
        }),
    );

    check(
        "project rules",
        Ledger::load(cwd)
            .map(|ledger| match ledger.constraints().len() {
                0 => "none set".to_owned(),
                n => format!("{n} checked, {} reminders", ledger.reminders().len()),
            })
            .map_err(|err| err.to_string()),
    );

    check(
        "permissions",
        tc_tools::Policy::load_with_settings(cwd).map(|policy| {
            let built_in = policy.built_in_rule_count();
            let user = policy.user_rule_count();
            if user == 0 {
                format!("{built_in} built-in default deny rule(s), no custom rules")
            } else {
                format!(
                    "{built_in} built-in default deny rule(s), {user} user rule(s) in .truecode/permissions.toml and settings.json"
                )
            }
        }),
    );
    check(
        "settings",
        tc_config::settings::Settings::load(cwd)
            .map(|loaded| {
                let hooks = loaded.settings.hook_entries().len();
                let mcp = loaded.settings.mcp_servers.len();
                let plugins = loaded.settings.plugins.enabled.len()
                    + loaded.settings.plugins.enabled_plugins.len();
                format!(
                    "{} layer(s), {hooks} hook(s), {mcp} MCP server(s), {plugins} plugin switch(es)",
                    loaded.sources.len()
                )
            })
            .map_err(|err| err.to_string()),
    );
    check(
        "plugins",
        Ok({
            let catalog = tc_agent::plugins::discover(cwd);
            let enabled = catalog.plugins.iter().filter(|plugin| plugin.enabled).count();
            format!("{enabled} of {} plugin(s) enabled", catalog.plugins.len())
        }),
    );
    check(
        "threads",
        Ok({
            let dir = cwd.join(tc_config::PROJECT_DIR).join("threads");
            let count = std::fs::read_dir(&dir).map_or(0, |entries| {
                entries.flatten().filter(|entry| entry.path().is_file()).count()
            });
            format!("{count} thread tree(s) recorded — `truecode threads`")
        }),
    );
    check(
        "labs",
        Ok(if config.labs.enabled.is_empty() {
            "none enabled (experimental features are opt-in)".to_owned()
        } else {
            format!("enabled: {}", config.labs.enabled.join(", "))
        }),
    );
    check(
        "lsp",
        tc_tools::lsp::detect_servers(cwd).map(|servers| {
            let available = servers.iter().filter(|server| server.available).count();
            format!("{available} of {} server(s) installed — nothing is downloaded", servers.len())
        }),
    );

    let instructions = tc_config::instructions::load(cwd);
    check(
        "project notes",
        Ok(if instructions.is_empty() {
            "none (TRUECODE.md / AGENTS.md / CLAUDE.md)".to_owned()
        } else {
            instructions.sources.join(", ")
        }),
    );
    check(
        "project skills",
        Ok(
            match tc_tools::skills::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd)).len()
            {
                0 => "none in .truecode/skills, .claude/skills or plugins".to_owned(),
                n => format!("{n} discovered"),
            },
        ),
    );

    // Written to on every session; a read-only checkout degrades to no log, which
    // silently costs undo and replay.
    let sessions = cwd.join(".truecode").join("sessions");
    check(
        "session dir",
        std::fs::create_dir_all(&sessions)
            .map(|()| format!("writable — {}", sessions.display()))
            .map_err(|err| format!("not writable: {err} (undo and replay will be unavailable)")),
    );

    println!();
    if ready {
        println!(
            "Ready. Start with `truecode`, or `truecode --permission-mode write` to let it edit."
        );
    } else {
        println!("Fix the FAIL lines above, then run `truecode doctor` again.");
    }
    ready
}

/// Prints the project's rules.
///
/// Checked and unchecked rules are listed separately, because a user who cannot
/// tell them apart will trust a reminder as if it were enforced.
fn print_constraints(cwd: &Path) -> anyhow::Result<()> {
    let ledger = Ledger::load(cwd)?;

    if ledger.is_empty() {
        println!("No rules. Create {} to add some.", tc_tools::constraints::CONSTRAINTS_FILE);
        return Ok(());
    }

    if !ledger.constraints().is_empty() {
        println!("Checked automatically before any change is applied:");
        for rule in ledger.constraints() {
            println!("  [x] {}", rule.description);
        }
    }
    if !ledger.reminders().is_empty() {
        println!(
            "
Sent to the model but NOT checked:"
        );
        for note in ledger.reminders() {
            println!("  [ ] {note}");
        }
    }
    Ok(())
}

/// Prints the model catalogue.
///
/// Prices are shown rather than hidden so that a stale assumption is visible
/// instead of quietly producing a wrong cost estimate.
fn print_models(config: &Config, filter: Option<&str>) -> anyhow::Result<()> {
    if let Ok(vendor) = config.vendor() {
        // For a gateway the list has to be live: OpenRouter proxies hundreds of
        // models and the catalogue changes weekly, so a compiled-in table would
        // be wrong the day it shipped.
        if vendor.id == "openrouter" {
            return remote::print_gateway_models(filter);
        }
        // Local servers and custom endpoints can list what they actually serve.
        if vendor.id == "custom" || vendor.local {
            let base = config.model_info().map(|info| info.base_url);
            if let Ok(base) = base {
                let key = config.api_key().unwrap_or_default();
                if !base.is_empty() && remote::print_openai_models(&base, &key, filter)? {
                    return Ok(());
                }
                println!(
                    "Could not fetch a live list from {base}. Showing the built-in catalogue.\n"
                );
            } else {
                println!(
                    "Set `base_url` in .truecode/config.toml to list this endpoint's models.\n"
                );
            }
        }
    }

    println!("{:<40} {:>10}  {:>9}  {:>9}", "MODEL", "CONTEXT", "IN/MTOK", "OUT/MTOK");
    for info in tc_config::catalog() {
        match info.price {
            Some(price) => println!(
                "{:<40} {:>10} {:>9.2} {:>10.2}",
                info.id, info.context_window, price.input_per_mtok, price.output_per_mtok
            ),
            // Shown as unknown rather than as zero: a confident 0.00 would be
            // read as "free", which is a costly thing to believe.
            None => {
                println!("{:<40} {:>10} {:>9} {:>10}", info.id, info.context_window, "?", "?");
            }
        }
    }
    println!("\nPrices are indicative list prices, not a billing source of truth.");
    if let Ok(vendor) = config.vendor() {
        println!(
            "Active provider: {} ({}). Any model id works with providers that accept model ids verbatim.",
            vendor.name,
            vendor.kind.label()
        );
    }
    println!(
        "Configure OpenRouter and `truecode models <filter>` asks it for the live list —\n\
         hundreds of models, real prices. A model true-code cannot price reports no cost\n\
         rather than an invented one."
    );
    Ok(())
}

/// Prints the available themes and marks the active one.
fn print_themes(config: &Config, cwd: &Path) {
    let entries = tc_config::theme::list_themes(cwd);
    println!("{:<14} {:<10} {:<9} DESCRIPTION", "THEME", "ACTIVE", "ACCENT");
    for entry in entries {
        let active = if entry.name == config.theme.name { "*" } else { "" };
        let origin = if entry.builtin { "built-in" } else { "custom" };
        println!(
            "{:<14} {:<10} {:<9} {} ({origin})",
            entry.name, active, entry.accent, entry.description
        );
    }
    println!(
        "\nSwitch in the TUI with `/theme <name>` or `/settings`.\n\
         Custom themes: .truecode/themes/<name>.toml or the user config themes folder.\n\
         Override any colour in the [theme] table of a config file."
    );
}

/// Prints the About facts: the product, the developer and the licenses.
fn print_about(json: bool) -> anyhow::Result<()> {
    let about = tc_config::about::get();
    if json {
        println!("{}", serde_json::to_string_pretty(&about)?);
        return Ok(());
    }

    println!("{} {} — {}", about.name, about.version, about.tagline);
    println!("{}", "─".repeat(72));
    for paragraph in about.about {
        println!("\n{paragraph}");
    }

    println!("\nAT A GLANCE");
    println!("  version      v{}", about.version);
    println!("  commands     {} (also true-code)", about.bin);
    println!("  license      {}", about.license);
    println!("  repository   {}", about.repository);
    println!("  website      {}", about.website);
    println!("  platform     {} · {}", std::env::consts::OS, std::env::consts::ARCH);

    println!("\nABOUT THE DEVELOPER — {}", about.developer);
    println!("  {}", about.developer_github);
    for paragraph in about.developer_prose {
        println!("\n{paragraph}");
    }

    println!("\nLICENSES");
    println!(
        "  {} is released under the {} license (full text: LICENSE).",
        about.name, about.license
    );
    println!("  Direct dependencies:");
    for krate in about.crates {
        println!("    {:<18} {:<22} {}", krate.name, krate.license, krate.purpose);
    }
    println!(
        "\n  Full license text: truecode about --json | python -c \"import json,sys; print(json.load(sys.stdin)['license_text'])\""
    );
    println!("  Third-party notices: THIRD-PARTY-NOTICES.md");

    println!("\nUPDATES");
    println!("  truecode update         check for a newer release (downloads nothing)");
    println!("  truecode update --yes   download, verify SHA-256 and install");
    println!("  releases: {}/releases/latest", about.repository);
    Ok(())
}

/// Prints the resolved configuration.
fn print_config(config: &Config, cwd: &Path) {
    // Both the raw setting and what it resolves to. Printing only the raw value
    // hides the step that actually goes wrong, and printing only the resolved
    // one hides where to edit it.
    println!("provider           {}", config.provider);
    match config.model_info() {
        Ok(info) => {
            println!(
                "model              {} -> {} ({})",
                config.model, info.api_model, info.vendor.name
            );
            if info.price.is_none() {
                println!("                   not in the local catalogue — sent as-is.");
                println!("                   A typo here surfaces as a 404 on the first request.");
            }
        }
        Err(err) => println!("model              {} — UNRESOLVED: {err}", config.model),
    }
    if let Some(base_url) = &config.base_url {
        println!("base url           {base_url}");
    }
    if let Some(style) = &config.api_style {
        println!("api style          {style}");
    }
    if config.api_key_env.is_some() {
        println!("api key env        custom variable from config");
    }
    println!("budget (session)   ${:.2}", config.budget.session_limit_usd);
    println!("warn at            {} %", config.budget.warn_at_percent);
    println!(
        "system prompt      {}",
        if config.system_prompt.is_some() { "custom" } else { "built-in default" }
    );
    println!("models (explore)   {}", config.models.explore.as_deref().unwrap_or("(main model)"));
    println!("models (edit)      {}", config.models.edit.as_deref().unwrap_or("(main model)"));
    println!("models (compact)   {}", config.models.compact.as_deref().unwrap_or("(main model)"));
    println!("models (decision)  {}", config.models.decision.as_deref().unwrap_or("(main model)"));
    println!(
        "context            repo_map={} max_files={}",
        config.context.repo_map, config.context.max_files
    );
    println!(
        "lsp                enabled={} timeout_ms={}",
        config.lsp.enabled, config.lsp.timeout_ms
    );
    println!("security           redact_secrets={}", config.security.redact_secrets);
    println!("repair             attempts={}", config.repair.attempts);
    println!(
        "theme              {} ({} colors overridden)",
        config.theme.name,
        config.theme.overridden_colours()
    );
    println!(
        "boot intro         {} ({}, {} ms)",
        if config.boot.enabled { "on" } else { "off" },
        config.boot.animation_label(),
        config.boot.duration_ms
    );
    match tc_config::user_config_path() {
        Some(path) => println!("user config        {}", path.display()),
        None => println!("user config        (no home directory found)"),
    }
    println!("project config     ./{}/{}", tc_config::PROJECT_DIR, tc_config::CONFIG_FILE);

    match config.api_key() {
        Ok(_) => println!("api key            found"),
        Err(err) => println!("api key            MISSING — {err}"),
    }

    let instructions = tc_config::instructions::load(cwd);
    if instructions.is_empty() {
        println!("project notes      none (TRUECODE.md / AGENTS.md / CLAUDE.md)");
    } else {
        println!("project notes      {}", instructions.sources.join(", "));
    }
    let skills = tc_tools::skills::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd));
    println!("project skills     {} discovered", skills.len());
    println!(
        "agents             max_depth={} write_subagents={}",
        config.agents.max_depth, config.agents.write_subagents
    );
    println!(
        "labs               {}",
        if config.labs.enabled.is_empty() {
            "none enabled (experimental features are opt-in)".to_owned()
        } else {
            format!("enabled: {}", config.labs.enabled.join(", "))
        }
    );
    println!(
        "settings           {} ({} layer(s))",
        tc_config::settings::project_settings_path(cwd).display(),
        tc_config::settings::Settings::load(cwd).map_or(0, |loaded| loaded.sources.len())
    );
}

/// Adds tools for enabled Labs features. Blood needs full mode and explicit
/// opt-in; it never appears in read-only or write sessions.
fn extend_labs_tools(tools: &mut ToolSet, config: &Config, mode: PermissionMode) {
    if config.labs_enabled("blood") && mode == PermissionMode::Full {
        tools.extend(vec![Box::new(tc_tools::BloodTool)]);
    }
}

/// Loads MCP configuration and merges servers contributed by plugins.
pub(crate) fn load_mcp_config(cwd: &Path) -> anyhow::Result<tc_mcp::McpConfig> {
    let mut config = tc_mcp::McpConfig::load(cwd)?;
    for (name, server) in tc_agent::plugins::collect_mcp_servers(cwd) {
        config.servers.entry(name).or_insert_with(|| tc_mcp::ServerConfig::from_settings(&server));
    }
    Ok(config)
}

/// Whether a Labs feature is enabled in the resolved configuration.
fn config_labs_enabled(cwd: &Path, id: &str) -> bool {
    Config::load(cwd).is_ok_and(|config| config.labs_enabled(id))
}

/// Rejects a Labs action until the user opts in.
fn require_lab(cwd: &Path, id: &str) -> anyhow::Result<()> {
    if config_labs_enabled(cwd, id) {
        return Ok(());
    }
    anyhow::bail!(
        "Labs feature `{id}` is disabled (off by default). Enable it with `truecode labs enable {id}` or `truecode labs enable all`."
    )
}

/// Returns the project or per-device settings.json path.
fn settings_path(cwd: &Path, global: bool) -> anyhow::Result<PathBuf> {
    if global {
        tc_config::settings::user_settings_path()
            .ok_or_else(|| anyhow::anyhow!("cannot determine the global settings directory"))
    } else {
        Ok(tc_config::settings::project_settings_path(cwd))
    }
}

/// Manages shell hooks in settings.json (list, test, add, install, remove).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn hooks_command(
    cwd: &Path,
    action: Option<&str>,
    name: Option<&str>,
    event: Option<&str>,
    command: Option<&str>,
    matcher: Option<&str>,
    timeout: Option<u64>,
    template: Option<&str>,
    global: bool,
) -> anyhow::Result<()> {
    match action.unwrap_or("list") {
        "list" => print_hooks(cwd),
        "test" => {
            let hooks = tc_agent::HookSet::load(cwd)?;
            let event_name = event.unwrap_or("PreToolUse");
            let Some(parsed) = tc_agent::hooks::Event::parse(event_name) else {
                anyhow::bail!(
                    "unknown hook event `{event_name}` — use PreToolUse, PostToolUse, Stop, UserPromptSubmit, SessionStart, SessionEnd, Notification, SubagentStop or PreCompact"
                );
            };
            let payload = tc_agent::hooks::HookPayload {
                tool: Some(matcher.unwrap_or("write_file").to_owned()),
                tool_input: Some(serde_json::json!({"path": "src/main.rs"})),
                prompt: Some("hook test".to_owned()),
                session_id: "hook-test".to_owned(),
                thread_id: Some("root".to_owned()),
                event_detail: None,
            };
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            let runs = runtime.block_on(hooks.run_rich(parsed, cwd, &payload));
            if runs.is_empty() {
                println!("No hooks matched {event_name}.");
                return Ok(());
            }
            let debug = config_labs_enabled(cwd, "hook-debugger");
            for run in runs {
                let (state, code) = match &run.outcome {
                    tc_agent::hooks::Outcome::Passed => ("passed".to_owned(), Some(0)),
                    tc_agent::hooks::Outcome::Refused(reason) => {
                        (format!("refused: {reason}"), Some(2))
                    }
                    tc_agent::hooks::Outcome::Failed(detail) => {
                        (format!("failed: {detail}"), Some(1))
                    }
                };
                println!("  {state}");
                if debug {
                    println!(
                        "    {}",
                        tc_tools::labs::explain_hook_exit(code, parsed.refuses_with_exit_code())
                    );
                    match tc_tools::labs::validate_hook_json(&run.output) {
                        Ok(summary) => println!("    {summary}"),
                        Err(err) => println!("    protocol error: {err}"),
                    }
                }
                if !run.output.trim().is_empty() {
                    println!("    {}", run.output.trim());
                }
            }
            Ok(())
        }
        "add" | "install" => {
            let template = template.map(|id| {
                tc_tools::labs::hook_template(id)
                    .ok_or_else(|| anyhow::anyhow!("unknown hook template `{id}` — available: format, secret-gate, notify-stop"))
            }).transpose()?;
            if template.is_some() {
                require_lab(cwd, "hook-templates")?;
            }
            let name = name
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| template.map(|template| template.name.to_owned()))
                .ok_or_else(|| anyhow::anyhow!("hooks add needs a name: truecode hooks add <name> --event PreToolUse --command 'cargo fmt --check'"))?;
            let event_raw = event
                .or_else(|| template.map(|template| template.event))
                .ok_or_else(|| anyhow::anyhow!("hooks add needs --event <name>"))?;
            let Some(parsed) = tc_agent::hooks::Event::parse(event_raw) else {
                anyhow::bail!("unknown hook event `{event_raw}`");
            };
            let shell = command
                .map(str::trim)
                .filter(|command| !command.is_empty())
                .or_else(|| template.map(|template| template.command))
                .ok_or_else(|| anyhow::anyhow!("hooks add needs --command '<shell command>'"))?;
            let matcher = matcher.or_else(|| template.and_then(|template| template.matcher));
            if let Some(template) = template {
                println!(
                    "Template `{}`: event {} · command `{}` · {}",
                    template.id, template.event, template.command, template.description
                );
            }
            let path = settings_path(cwd, global)?;
            let mut root = tc_config::settings::read_json_object(&path)?;
            let hooks = root.entry("hooks".to_owned()).or_insert_with(|| serde_json::json!({}));
            let Some(hooks) = hooks.as_object_mut() else {
                anyhow::bail!("`hooks` in {} must be an object", path.display());
            };
            let key = parsed.claude_name().to_owned();
            let groups = hooks.entry(key.clone()).or_insert_with(|| serde_json::json!([]));
            let Some(groups) = groups.as_array_mut() else {
                anyhow::bail!("`hooks.{key}` in {} must be an array", path.display());
            };
            if groups.iter().any(|group| {
                group.get("name").and_then(serde_json::Value::as_str) == Some(name.as_str())
            }) {
                anyhow::bail!("hook `{name}` already exists in {key} in {}", path.display());
            }
            let mut hook = serde_json::json!({
                "type": "command",
                "command": shell,
            });
            if let Some(seconds) = timeout {
                hook["timeout"] = serde_json::json!(seconds);
            }
            let mut group = serde_json::json!({
                "name": name,
                "hooks": [hook],
            });
            if let Some(pattern) = matcher {
                group["matcher"] = serde_json::json!(pattern);
            }
            groups.push(group);
            tc_config::settings::write_json_object(&path, &root)?;
            println!("Installed hook `{name}` for {key} in {}", path.display());
            Ok(())
        }
        "remove" => {
            let name = name.map(str::trim).filter(|name| !name.is_empty()).ok_or_else(|| {
                anyhow::anyhow!("hooks remove needs a name: truecode hooks remove <name>")
            })?;
            let path = settings_path(cwd, global)?;
            let mut root = tc_config::settings::read_json_object(&path)?;
            let Some(hooks) = root.get_mut("hooks").and_then(serde_json::Value::as_object_mut)
            else {
                anyhow::bail!("no settings hooks found in {}", path.display());
            };
            let mut removed = false;
            for groups in hooks.values_mut() {
                if let Some(groups) = groups.as_array_mut() {
                    let before = groups.len();
                    groups.retain(|group| {
                        group.get("name").and_then(serde_json::Value::as_str) != Some(name)
                    });
                    removed |= groups.len() != before;
                }
            }
            if !removed {
                anyhow::bail!("hook `{name}` is not installed in {}", path.display());
            }
            tc_config::settings::write_json_object(&path, &root)?;
            println!("Removed hook `{name}` from {}", path.display());
            Ok(())
        }
        other => {
            anyhow::bail!("unknown hooks action `{other}` — use list, test, add, install or remove")
        }
    }
}

/// Manages MCP servers through presets and layered settings.json.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn mcp_command(
    cwd: &Path,
    action: Option<&str>,
    name: Option<&str>,
    command: Option<&str>,
    args: &[String],
    rename: Option<&str>,
    global: bool,
) -> anyhow::Result<bool> {
    match action.unwrap_or("check") {
        "check" => print_mcp(cwd),
        "list" => {
            let config = load_mcp_config(cwd)?;
            if config.servers.is_empty() {
                println!("No MCP servers configured.");
                return Ok(true);
            }
            for (name, server) in &config.servers {
                println!(
                    "  {:<24} {:<9} {} {}",
                    name,
                    if server.enabled { "enabled" } else { "disabled" },
                    server.command,
                    server.args.join(" ")
                );
            }
            Ok(true)
        }
        "presets" => {
            println!("{}", tc_mcp::registry::render_presets());
            Ok(true)
        }
        "explain" => {
            require_lab(cwd, "mcp-catalog")?;
            let preset = name.ok_or_else(|| anyhow::anyhow!("mcp explain needs a preset id"))?;
            let text = tc_mcp::registry::explain_preset(preset).ok_or_else(|| {
                anyhow::anyhow!("unknown MCP preset `{preset}` — use `truecode mcp presets`")
            })?;
            print!("{text}");
            Ok(true)
        }
        "install" => {
            let preset = name.ok_or_else(|| {
                anyhow::anyhow!("mcp install needs a preset: truecode mcp install filesystem")
            })?;
            let path = tc_mcp::registry::install(preset, cwd, global, rename)
                .map_err(anyhow::Error::msg)?;
            println!("Installed MCP preset `{preset}` into {}", path.display());
            Ok(true)
        }
        "add" => {
            let name = name.ok_or_else(|| {
                anyhow::anyhow!("mcp add needs a name: truecode mcp add myserver --command npx --arg -y --arg pkg")
            })?;
            let command = command.ok_or_else(|| anyhow::anyhow!("mcp add needs --command"))?;
            let path = tc_mcp::registry::add_custom(
                name,
                command,
                args,
                &std::collections::BTreeMap::new(),
                cwd,
                global,
            )
            .map_err(anyhow::Error::msg)?;
            println!("Added MCP server `{name}` to {}", path.display());
            Ok(true)
        }
        "remove" => {
            let name = name.ok_or_else(|| anyhow::anyhow!("mcp remove needs a server name"))?;
            let path = tc_mcp::registry::remove(name, cwd, global).map_err(anyhow::Error::msg)?;
            println!("Removed MCP server `{name}` from {}", path.display());
            Ok(true)
        }
        "enable" | "disable" => {
            let name =
                name.ok_or_else(|| anyhow::anyhow!("mcp enable/disable needs a server name"))?;
            let enabled = action == Some("enable");
            let path = tc_mcp::registry::set_enabled(name, cwd, global, enabled)
                .map_err(anyhow::Error::msg)?;
            println!(
                "{} MCP server `{name}` in {}",
                if enabled { "Enabled" } else { "Disabled" },
                path.display()
            );
            Ok(true)
        }
        other => anyhow::bail!(
            "unknown mcp action `{other}` — use check, list, presets, explain, install, add, remove, enable or disable"
        ),
    }
}

/// Lists, shows, installs, removes or scaffolds skills.
#[allow(clippy::too_many_arguments)]
fn skills_command(
    cwd: &Path,
    show: Option<&str>,
    install: Option<&str>,
    remove: Option<&str>,
    init: Option<&str>,
    name: Option<&str>,
    lint: bool,
    global: bool,
) -> anyhow::Result<()> {
    if lint {
        require_lab(cwd, "skill-linter")?;
        let mut roots = vec![
            cwd.join(tc_config::PROJECT_DIR).join("skills"),
            cwd.join(".claude").join("skills"),
            cwd.join(".agents").join("skills"),
        ];
        roots.extend(tc_agent::plugins::skill_dirs(cwd));
        let mut findings = tc_tools::labs::lint_skill_roots(&roots);
        if let Some(filter) = show {
            findings.retain(|finding| {
                finding.path.to_ascii_lowercase().contains(&filter.to_ascii_lowercase())
            });
        }
        print!("{}", tc_tools::labs::render_skill_findings(&findings));
        return Ok(());
    }
    if let Some(source) = install {
        let path =
            tc_tools::skills::install(source, cwd, global, name).map_err(anyhow::Error::msg)?;
        println!("Installed skill into {}", path.display());
        return Ok(());
    }
    if let Some(name) = remove {
        let path = tc_tools::skills::remove(name, cwd, global).map_err(anyhow::Error::msg)?;
        println!("Removed skill `{name}` from {}", path.display());
        return Ok(());
    }
    if let Some(name) = init {
        let path = tc_tools::skills::scaffold(name, cwd, global).map_err(anyhow::Error::msg)?;
        println!("Created skill scaffold at {}", path.display());
        return Ok(());
    }
    print_skills(cwd, show)
}

/// Lists, installs, removes, scaffolds, enables or disables plugins.
#[allow(clippy::too_many_lines)]
fn plugins_command(
    cwd: &Path,
    action: Option<&str>,
    source: Option<&str>,
    name: Option<&str>,
    global: bool,
) -> anyhow::Result<()> {
    match action.unwrap_or("list") {
        "list" => print_plugins(cwd),
        "install" => {
            let source = source
                .ok_or_else(|| anyhow::anyhow!("plugins install needs a folder or git URL"))?;
            let path = tc_agent::plugins::install(source, cwd, global, name)
                .map_err(anyhow::Error::msg)?;
            println!("Installed plugin into {}", path.display());
            if config_labs_enabled(cwd, "plugin-trust") {
                let plugin_name = name
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .or_else(|| {
                        path.file_name().and_then(|value| value.to_str()).map(str::to_owned)
                    })
                    .unwrap_or_else(|| "plugin".to_owned());
                match tc_config::plugin_trust::verify_plugin(cwd, &path, &plugin_name, true) {
                    Ok(report) => {
                        println!("Plugin trust: {:?} (allowed={})", report.status, report.allowed);
                        if !report.warning.is_empty() {
                            println!("WARNING: {}", report.warning);
                        }
                        if !report.allowed {
                            println!(
                                "Review the plugin, then run `truecode labs run plugin-trust trust <path> {plugin_name}`."
                            );
                        }
                    }
                    Err(err) => println!("WARNING: plugin trust check failed: {err}"),
                }
            }
            Ok(())
        }
        "remove" => {
            let name = name
                .or(source)
                .ok_or_else(|| anyhow::anyhow!("plugins remove needs a plugin name"))?;
            let path = tc_agent::plugins::remove(name, cwd, global).map_err(anyhow::Error::msg)?;
            println!("Removed plugin `{name}` from {}", path.display());
            Ok(())
        }
        "scaffold" | "init" => {
            let name = name
                .or(source)
                .ok_or_else(|| anyhow::anyhow!("plugins scaffold needs a plugin name"))?;
            let path =
                tc_agent::plugins::scaffold(name, cwd, global).map_err(anyhow::Error::msg)?;
            println!("Scaffolded plugin `{name}` at {}", path.display());
            Ok(())
        }
        "explain" => {
            require_lab(cwd, "extension-inspector")?;
            print!("{}", tc_tools::labs::extension_sources(cwd, name.or(source)));
            Ok(())
        }
        "preview" => {
            require_lab(cwd, "plugin-preview")?;
            let raw = source
                .or(name)
                .ok_or_else(|| anyhow::anyhow!("plugins preview needs a local plugin folder"))?;
            let path = cwd.join(raw);
            let path = if path.exists() { path } else { PathBuf::from(raw) };
            print!("{}", tc_tools::labs::plugin_preview(&path).map_err(anyhow::Error::msg)?);
            Ok(())
        }
        "enable" | "disable" => {
            let name = name
                .or(source)
                .ok_or_else(|| anyhow::anyhow!("plugins enable/disable needs a plugin name"))?;
            let path = settings_path(cwd, global)?;
            let mut root = tc_config::settings::read_json_object(&path)?;
            let plugins = root.entry("plugins".to_owned()).or_insert_with(|| serde_json::json!({}));
            let Some(plugins) = plugins.as_object_mut() else {
                anyhow::bail!("`plugins` in {} must be an object", path.display());
            };
            let enabled_now = action == Some("enable");
            let enabled_plugins =
                plugins.entry("enabledPlugins".to_owned()).or_insert_with(|| serde_json::json!({}));
            if let Some(map) = enabled_plugins.as_object_mut() {
                map.insert(name.to_owned(), serde_json::Value::Bool(enabled_now));
            }
            let disabled =
                plugins.entry("disabled".to_owned()).or_insert_with(|| serde_json::json!([]));
            if let Some(list) = disabled.as_array_mut() {
                list.retain(|item| item.as_str() != Some(name));
                if !enabled_now {
                    list.push(serde_json::Value::String(name.to_owned()));
                }
            }
            tc_config::settings::write_json_object(&path, &root)?;
            println!(
                "{} plugin `{name}` in {}",
                if enabled_now { "Enabled" } else { "Disabled" },
                path.display()
            );
            Ok(())
        }
        other => anyhow::bail!(
            "unknown plugins action `{other}` — use list, install, remove, scaffold, explain, preview, enable or disable"
        ),
    }
}

/// Lists Labs features, toggles them, prints the manifest or runs one feature.
#[allow(clippy::too_many_lines)]
fn labs_command(
    cwd: &Path,
    action: Option<&str>,
    id: Option<&str>,
    args: &[String],
    global: bool,
) -> anyhow::Result<()> {
    match action.unwrap_or("list") {
        "list" => {
            let config = Config::load(cwd)?;
            println!("{}\n", tc_config::labs::describe_status(&config.labs.enabled));
            println!(
                "Enable with `truecode labs enable <id>` or `truecode labs enable all`. \
                 Run one with `truecode labs run <id> [args]`. Labs features are experimental, \
                 may be unstable and are not for production-critical work."
            );
            Ok(())
        }
        "enable" | "disable" => {
            let requested = id
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| anyhow::anyhow!("labs enable/disable needs a feature id"))?;
            let enable = action == Some("enable");
            let targets: Vec<String> = if requested.eq_ignore_ascii_case("all") {
                tc_config::labs::ids().into_iter().map(str::to_owned).collect()
            } else if tc_config::labs::find(requested).is_some() {
                vec![requested.to_owned()]
            } else {
                anyhow::bail!(
                    "unknown Labs feature `{requested}` — available: {}",
                    tc_config::labs::ids().join(", ")
                );
            };
            let path = settings_path(cwd, global)?;
            let mut root = tc_config::settings::read_json_object(&path)?;
            let labs = root.entry("labs".to_owned()).or_insert_with(|| serde_json::json!({}));
            let Some(labs) = labs.as_object_mut() else {
                anyhow::bail!("`labs` in {} must be an object", path.display());
            };
            let enabled = labs.entry("enabled".to_owned()).or_insert_with(|| serde_json::json!([]));
            let Some(list) = enabled.as_array_mut() else {
                anyhow::bail!("`labs.enabled` in {} must be an array", path.display());
            };
            for target in &targets {
                list.retain(|item| item.as_str() != Some(target.as_str()));
                if enable {
                    list.push(serde_json::Value::String(target.clone()));
                }
            }
            tc_config::settings::write_json_object(&path, &root)?;
            println!(
                "{} Labs feature(s) `{}` in {}. Labs features are experimental; review docs/LABS.md.",
                if enable { "Enabled" } else { "Disabled" },
                targets.join(", "),
                path.display()
            );
            Ok(())
        }
        "manifest" => {
            require_lab(cwd, "labs-manifest")?;
            let manifest = tc_tools::labs::labs_manifest(cwd);
            let mode = id
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .or_else(|| args.first().map(String::as_str));
            if mode.is_some_and(|mode| mode.eq_ignore_ascii_case("json")) {
                println!("{}", serde_json::to_string_pretty(&manifest)?);
            } else {
                println!("{}", render_labs_manifest(&manifest));
            }
            Ok(())
        }
        "run" => {
            let feature = id
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| anyhow::anyhow!("labs run needs a feature id"))?;
            if tc_config::labs::find(feature).is_none() {
                anyhow::bail!(
                    "unknown Labs feature `{feature}` — available: {}",
                    tc_config::labs::ids().join(", ")
                );
            }
            require_lab(cwd, feature)?;
            run_lab_feature(cwd, feature, args)
        }
        other => anyhow::bail!(
            "unknown labs action `{other}` — use list, enable, disable, manifest or run"
        ),
    }
}

/// Human-readable rendering of the Labs manifest.
fn render_labs_manifest(manifest: &serde_json::Value) -> String {
    let mut out = String::from("true-code Labs manifest (experimental, off by default)\n");
    let enabled: Vec<&str> = manifest["enabled"]
        .as_array()
        .map(|items| items.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "Enabled: {}\n",
        if enabled.is_empty() { "none".to_owned() } else { enabled.join(", ") }
    );
    if let Some(features) = manifest["features"].as_array() {
        for feature in features {
            let id = feature["id"].as_str().unwrap_or("-");
            let on = feature["enabled"].as_bool().unwrap_or(false);
            let _ = writeln!(
                out,
                "  [{}] {:<20} {}  ({})\n       Agent intervention: {}",
                if on { "on" } else { "off" },
                id,
                feature["summary"].as_str().unwrap_or(""),
                feature["required_mode"].as_str().unwrap_or("read-only"),
                feature["intervention"].as_str().unwrap_or("")
            );
        }
    }
    out.push_str("\nNever treat this manifest as permission to bypass approvals.\n");
    out
}

/// Runs one enabled Labs feature with positional arguments.
#[allow(clippy::too_many_lines)]
fn run_lab_feature(cwd: &Path, feature: &str, args: &[String]) -> anyhow::Result<()> {
    let arg =
        |index: usize| args.get(index).map(String::as_str).filter(|value| !value.trim().is_empty());
    match feature {
        "secret-gate" => {
            let staged = arg(0) != Some("worktree");
            let findings = if staged {
                tc_tools::labs::secret_gate_diff(cwd, true).map_err(anyhow::Error::msg)?
            } else {
                tc_tools::labs::secret_gate_workspace(cwd).map_err(anyhow::Error::msg)?
            };
            match tc_tools::labs::render_secret_findings(
                &findings,
                if staged { "staged diff" } else { "working tree" },
            ) {
                Ok(message) => {
                    println!("{message}");
                    Ok(())
                }
                Err(message) => anyhow::bail!(message),
            }
        }
        "net-ledger" => {
            if arg(0) == Some("clear") {
                tc_tools::labs::clear_network_ledger(cwd).map_err(anyhow::Error::msg)?;
                println!("Network ledger cleared.");
            } else {
                print!(
                    "{}",
                    tc_tools::labs::render_network_ledger(&tc_tools::labs::read_network_ledger(
                        cwd
                    ))
                );
            }
            Ok(())
        }
        "tripwire" => {
            let Some(path) = arg(0) else {
                anyhow::bail!("labs run tripwire needs a path: truecode labs run tripwire .env");
            };
            if let Some(reason) = tc_tools::labs::sensitive_path(path) {
                println!("TRIPWIRE {path}: {reason} (explicit confirmation required)");
            } else if tc_tools::labs::policy_path(path) {
                println!(
                    "POLICY TRIPWIRE {path}: permission/settings change needs explicit confirmation"
                );
            } else {
                println!("No tripwire for {path}.");
            }
            Ok(())
        }
        "prompt-shield" => {
            let sample = args.join(" ");
            if sample.trim().is_empty() {
                println!(
                    "Prompt shield warns when tool output contains instruction-like text near secrets or URLs. Pass text: truecode labs run prompt-shield '<text>'."
                );
            } else if let Some(warning) = tc_tools::labs::shield_output(&sample) {
                println!("{warning}");
            } else {
                println!("No exfiltration-style instruction pattern detected.");
            }
            Ok(())
        }
        "policy-guard" => {
            if arg(0) == Some("accept") {
                println!(
                    "{}",
                    tc_tools::labs::policy_guard_accept(cwd).map_err(anyhow::Error::msg)?
                );
                return Ok(());
            }
            let (report, weakened) = tc_tools::labs::policy_guard_report(cwd);
            print!("{report}");
            if weakened {
                anyhow::bail!(
                    "Policy guard detected a weakened permission rule. Review the change and run `truecode labs run policy-guard accept` only if intended."
                );
            }
            Ok(())
        }
        "deploy-canary" => {
            print!("{}", tc_tools::labs::deploy_canary_plan(cwd, arg(0)));
            Ok(())
        }
        "release-notes" => {
            print!("{}", tc_tools::labs::release_notes(cwd, arg(0)).map_err(anyhow::Error::msg)?);
            Ok(())
        }
        "ci-triage" => {
            let Some(path) = arg(0) else {
                anyhow::bail!(
                    "labs run ci-triage needs a log file: truecode labs run ci-triage ci.log"
                );
            };
            let resolved = cwd.join(path);
            let raw = std::fs::read_to_string(&resolved)
                .map_err(|err| anyhow::anyhow!("cannot read {}: {err}", resolved.display()))?;
            print!("{}", tc_tools::labs::ci_triage(&raw));
            Ok(())
        }
        "format-changed" => {
            let changed = tc_tools::labs::changed_files(cwd).map_err(anyhow::Error::msg)?;
            let formatters = tc_tools::labs::detect_formatters(cwd, &changed);
            if formatters.is_empty() {
                println!("No matching formatter for changed files.");
                return Ok(());
            }
            for formatter in &formatters {
                println!("{}: {} {}", formatter.name, formatter.command, formatter.files.join(" "));
            }
            if arg(0) == Some("apply") {
                for formatter in &formatters {
                    match tc_tools::labs::apply_formatter(cwd, formatter) {
                        Ok(message) => println!("{message}"),
                        Err(message) => anyhow::bail!(message),
                    }
                }
                println!("Formatters applied only to the listed changed files.");
            } else {
                println!(
                    "Plan only; nothing was executed. Run with `apply` to format these changed files (still needs a clean review)."
                );
            }
            Ok(())
        }
        "deps-diff" => {
            print!("{}", tc_tools::labs::dependency_diff(cwd, arg(0)));
            Ok(())
        }
        "docker-preflight" => {
            let explicit = arg(0).map(|path| cwd.join(path));
            print!("{}", tc_tools::labs::docker_preflight(cwd, explicit.as_deref()));
            Ok(())
        }
        "blood-probe" => {
            print!("{}", tc_tools::labs::blood_probe(cwd));
            Ok(())
        }
        "prompt-compat" => {
            print!("{}", tc_tools::labs::prompt_compat_report(cwd));
            Ok(())
        }
        "prompt-playground" => {
            let config = Config::load(cwd)?;
            print!("{}", prompt_playground(cwd, &config));
            Ok(())
        }
        "diff-summary" => {
            print!(
                "{}",
                tc_tools::labs::diff_summary_for(cwd, arg(0)).map_err(anyhow::Error::msg)?
            );
            Ok(())
        }
        "extension-inspector" => {
            print!("{}", tc_tools::labs::extension_sources(cwd, arg(0)));
            Ok(())
        }
        "mcp-catalog" => {
            if let Some(preset) = arg(0) {
                let text = tc_mcp::registry::explain_preset(preset).ok_or_else(|| {
                    anyhow::anyhow!("unknown MCP preset `{preset}` — use `truecode mcp presets`")
                })?;
                print!("{text}");
            } else {
                println!("{}", tc_mcp::registry::render_presets());
            }
            Ok(())
        }
        "skill-linter" => {
            let mut roots = vec![
                cwd.join(tc_config::PROJECT_DIR).join("skills"),
                cwd.join(".claude").join("skills"),
                cwd.join(".agents").join("skills"),
            ];
            roots.extend(tc_agent::plugins::skill_dirs(cwd));
            print!(
                "{}",
                tc_tools::labs::render_skill_findings(&tc_tools::labs::lint_skill_roots(&roots))
            );
            Ok(())
        }
        "hook-templates" => {
            print!("{}", tc_tools::labs::render_hook_templates());
            Ok(())
        }
        "hook-debugger" => {
            let event_name = arg(0).unwrap_or("PreToolUse");
            println!(
                "Hook debugger: replay an event with `truecode hooks test --event {event_name}`. Exit codes: 0 pass, 2 refuse on PreToolUse/UserPromptSubmit/Stop/PreCompact, other non-zero fail; JSON decisions are validated. Replay never runs the matched tool."
            );
            Ok(())
        }
        "plugin-preview" => {
            let Some(path) = arg(0) else {
                anyhow::bail!("labs run plugin-preview needs a local plugin folder");
            };
            let folder = cwd.join(path);
            let folder = if folder.exists() { folder } else { PathBuf::from(path) };
            print!("{}", tc_tools::labs::plugin_preview(&folder).map_err(anyhow::Error::msg)?);
            Ok(())
        }
        "labs-manifest" => {
            let manifest = tc_tools::labs::labs_manifest(cwd);
            if arg(0) == Some("json") {
                println!("{}", serde_json::to_string_pretty(&manifest)?);
            } else {
                println!("{}", render_labs_manifest(&manifest));
            }
            Ok(())
        }
        "thread-budget" => {
            let Some(runtime) = tc_agent::threads::ThreadRuntime::latest(cwd) else {
                println!("No subagent threads recorded yet.");
                return Ok(());
            };
            let snapshot = runtime.remaining_budget();
            println!(
                "Thread budget: tokens {} used / {}; cost ${:.4} used / ${:.2}{}",
                snapshot.used_tokens,
                if snapshot.total_tokens == 0 {
                    "unlimited".to_owned()
                } else {
                    snapshot.total_tokens.to_string()
                },
                snapshot.used_cost_usd,
                snapshot.total_cost_usd,
                snapshot
                    .remaining_cost_usd
                    .map_or_else(String::new, |left| format!(" (${left:.4} left)"))
            );
            println!("{}", runtime.tree());
            Ok(())
        }
        "thread-mailbox" => {
            let Some(runtime) = tc_agent::threads::ThreadRuntime::latest(cwd) else {
                println!("No subagent threads recorded yet.");
                return Ok(());
            };
            let root = runtime.root_id();
            print!("{}", runtime.mailbox_digest(&root).map_err(anyhow::Error::msg)?);
            Ok(())
        }
        "tool-hints" => {
            println!("{}", tc_tools::labs::tool_hints_section().trim());
            Ok(())
        }
        other => {
            if labs_extra::run_lab_feature(cwd, other, args)? {
                return Ok(());
            }
            anyhow::bail!(
                "Labs feature `{other}` has no standalone command; use its integrated command or see docs/LABS.md"
            )
        }
    }
}

/// Renders the prompt/context sections locally with secrets redacted.
fn prompt_playground(cwd: &Path, config: &Config) -> String {
    let mut out = String::from(
        "Prompt-fragment playground (read-only, no provider call, secrets redacted)\n",
    );
    let _ = writeln!(out, "provider/model: {} / {}", config.provider, config.model);
    let _ = writeln!(
        out,
        "effort: {} · mode overrides are applied by the session",
        config.effort.label()
    );
    let _ = writeln!(
        out,
        "system_prompt override: {}",
        if config.system_prompt.is_some() { "set" } else { "none (built-in prompt)" }
    );
    for name in ["TRUECODE.md", "AGENTS.md", "CLAUDE.md"] {
        let path = cwd.join(name);
        if let Ok(raw) = std::fs::read_to_string(&path) {
            let _ = writeln!(
                out,
                "\n— {} ({} chars) —\n{}",
                name,
                raw.chars().count(),
                tc_tools::labs::redacted_preview(&raw, 600)
            );
        }
    }
    if config.context.repo_map {
        let map = tc_tools::repomap::load_or_build(cwd, config.context.max_files);
        let summary = map.summary(1_200);
        let _ = writeln!(
            out,
            "\n— repo map ({} files, {} symbols) —\n{}",
            map.files.len(),
            map.symbol_count(),
            tc_tools::labs::redacted_preview(&summary, 1_200)
        );
    } else {
        out.push_str("\n— repo map: disabled by [context] repo_map = false —\n");
    }
    let skills = tc_tools::skills::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd));
    let _ = writeln!(
        out,
        "\n— skills kept in prompt by description ({}): {} —",
        skills.len(),
        skills.iter().map(|skill| skill.name.as_str()).collect::<Vec<_>>().join(", ")
    );
    match tc_agent::HookSet::load(cwd) {
        Ok(hooks) => {
            let _ = writeln!(out, "\n— hooks: {} configured —", hooks.len());
        }
        Err(err) => {
            let _ = writeln!(out, "\n— hooks: could not load: {err} —");
        }
    }
    if let Ok(servers) = load_mcp_config(cwd) {
        let _ = writeln!(out, "\n— MCP servers configured: {} —", servers.servers.len());
    }
    if let Ok(commands) = tc_agent::commands::load(cwd) {
        let _ = writeln!(out, "\n— project commands: {} —", commands.len());
    }
    out.push_str(
        "\nNo model request was made. Use this to inspect prompt composition before a session.\n",
    );
    out
}

/// Shows persistent subagent threads for a session or the newest registry.
fn threads_command(cwd: &Path, session: Option<&str>, json: bool) -> anyhow::Result<()> {
    let runtime = match session {
        Some(id) => tc_agent::threads::ThreadRuntime::load(cwd, id),
        None => tc_agent::threads::ThreadRuntime::latest(cwd),
    };
    let Some(runtime) = runtime else {
        println!("No subagent threads recorded yet.");
        return Ok(());
    };
    if json {
        println!("{}", runtime.to_json().map_err(anyhow::Error::msg)?);
    } else {
        println!("{}", runtime.tree());
    }
    Ok(())
}

/// Shows the resolved layered settings and their sources.
fn print_settings(cwd: &Path) {
    match tc_config::settings::Settings::load(cwd) {
        Ok(loaded) => {
            println!("Settings layers:");
            if loaded.sources.is_empty() {
                println!("  (no settings.json files found)");
            }
            for source in &loaded.sources {
                println!("  {}", source.display());
            }
            if !loaded.warnings.is_empty() {
                println!("Warnings:");
                for warning in &loaded.warnings {
                    println!("  {warning}");
                }
            }
            let settings = &loaded.settings;
            println!("\nHooks: {}", settings.hook_entries().len());
            println!("MCP servers: {}", settings.mcp_servers.len());
            println!(
                "Permissions: {} allow, {} ask, {} deny",
                settings.permissions.allow.len(),
                settings.permissions.ask.len(),
                settings.permissions.deny.len()
            );
            println!(
                "Plugins: {} enabled, {} disabled",
                settings.plugins.enabled.len(),
                settings.plugins.disabled.len()
            );
            if settings.labs.enabled.is_empty() {
                println!("Labs: none enabled");
            } else {
                println!("Labs: {}", settings.labs.enabled.join(", "));
            }
        }
        Err(err) => println!("Could not load settings: {err}"),
    }
    if let Ok(config) = Config::load(cwd) {
        println!("\nResolved configuration:");
        println!("  provider: {}", config.provider);
        println!("  model: {}", config.model);
        println!("  effort: {}", config.effort.label());
        println!(
            "  agents: max_depth {}, write_subagents {}",
            config.agents.max_depth, config.agents.write_subagents
        );
        println!(
            "  labs: {}",
            if config.labs.enabled.is_empty() {
                "none".to_owned()
            } else {
                config.labs.enabled.join(", ")
            }
        );
    }
}

/// Detects deployment providers and renders the dry-run plan.
fn deploy_command(cwd: &Path, provider: Option<&str>, _dry_run: bool) -> anyhow::Result<()> {
    let plan = tc_tools::deploy::detect(cwd);
    if let Some(provider) = provider {
        if !plan.providers.iter().any(|entry| entry.provider == provider) {
            let names: Vec<&str> =
                plan.providers.iter().map(|entry| entry.provider.as_str()).collect();
            anyhow::bail!(
                "provider `{provider}` was not detected — detected: {}",
                if names.is_empty() { "none".to_owned() } else { names.join(", ") }
            );
        }
        println!("Selected provider: {provider}\n");
    }
    print!("{}", tc_tools::deploy::render_plan(&plan));
    if config_labs_enabled(cwd, "deploy-canary") {
        println!();
        print!("{}", tc_tools::labs::deploy_canary_plan(cwd, provider));
    }
    Ok(())
}

/// Shows the configured hooks.
///
/// Worth its own command for the same reason `constraints` is: these run shell
/// commands with your privileges, from a file in the repository, and you should
/// be able to see what they are without reading TOML.
fn print_hooks(cwd: &Path) -> anyhow::Result<()> {
    use tc_agent::hooks::REFUSE;

    let hooks = tc_agent::HookSet::load(cwd)?;
    if hooks.is_empty() {
        println!(
            "No hooks configured.

             Add them to .{}/{} — for example:

               [[hook]]
               event = \"pre-tool\"      # pre-tool | post-tool | stop
               matches = \"write_file|patch\"
               command = \"cargo fmt --check\"",
            tc_config::PROJECT_DIR.trim_start_matches('.'),
            tc_agent::hooks::HOOKS_FILE
        );
        return Ok(());
    }

    for hook in hooks.iter() {
        let event = hook.event.label();
        let scope = match (&hook.matches, hook.event) {
            (_, tc_agent::hooks::Event::Stop) => "at the end of a run".to_owned(),
            (Some(pattern), _) => format!("tools matching /{pattern}/"),
            (None, _) => "every tool".to_owned(),
        };
        println!(
            "  {event}  {scope}
            $ {}",
            hook.command
        );
    }

    println!(
        "
Hooks run shell commands with your privileges, from a file in this"
    );
    println!("repository. A pre-tool hook exiting {REFUSE} refuses the call; any other");
    println!("failure is reported but does not block.");
    Ok(())
}

/// Runs the guided setup: choose a provider, store a key, then check the setup.
///
/// This is the terminal counterpart to the desktop onboarding: the same steps,
/// the same checks, no TUI required. Without a terminal it prints what is
/// missing instead of waiting for input.
///
/// Returns whether the setup is ready afterwards.
fn setup(cwd: &Path) -> anyhow::Result<bool> {
    use std::io::{IsTerminal as _, Write as _};

    let mut config = Config::load(cwd)?;
    println!("true-code setup\n");
    println!("  project   {}", cwd.display());
    println!("  provider  {}", config.provider);
    println!("  model     {}", config.model);

    let current = config.vendor().ok().copied();
    if config.api_key().is_err() {
        let Some(vendor) = current else {
            println!("\nSet `provider` in .truecode/config.toml first.");
            return Ok(false);
        };
        if vendor.key_required {
            println!("\nNo API key found for {}.", vendor.name);
        }

        if !std::io::stdin().is_terminal() {
            println!("\nRun `truecode auth login {}` in a terminal to store a key.", vendor.id);
            return Ok(false);
        }

        println!("\nProviders:");
        let vendors = tc_config::catalog::VENDORS;
        for (index, entry) in vendors.iter().enumerate() {
            let key = if entry.key_required { "needs a key" } else { "no key needed" };
            println!("  {:>2}.  {:<14} {:<26} {}", index + 1, entry.id, entry.name, key);
        }
        print!("\nChoose a provider [Enter keeps {}]: ", vendor.id);
        std::io::stdout().flush()?;
        let mut choice = String::new();
        std::io::stdin().read_line(&mut choice)?;
        let choice = choice.trim();
        let chosen = if choice.is_empty() {
            vendor
        } else {
            let index: usize = choice
                .parse()
                .map_err(|_| anyhow::anyhow!("`{choice}` is not a number from the list"))?;
            vendors
                .get(index.wrapping_sub(1))
                .copied()
                .ok_or_else(|| anyhow::anyhow!("pick a number between 1 and {}", vendors.len()))?
        };

        if chosen.key_required {
            println!("Get a key at {}", chosen.signup_url);
            // Read without echo: a key pasted into a terminal otherwise lands in
            // the scrollback and, on most shells, in the history file.
            let key = rpassword::prompt_password(format!("{} API key: ", chosen.name))?;
            if key.trim().is_empty() {
                anyhow::bail!("nothing entered — no key was stored");
            }
            tc_config::secrets::store(&chosen, key.trim())?;
            println!("Stored the key in the system keyring.");
        }

        if config.provider != chosen.id {
            println!(
                "Using {} with {} — change it in .truecode/config.toml or with --model.",
                chosen.name, chosen.default_model
            );
            tc_config::remember_provider(cwd, chosen.id, chosen.default_model)?;
        }
        if !chosen.key_required && (chosen.local || chosen.id == "custom") {
            println!(
                "Adjust base URL, API style or the local model in .truecode/config.toml if needed."
            );
        }
        config = Config::load(cwd)?;
    } else {
        println!("\nAPI key found — nothing to store.");
    }

    println!();
    let ready = doctor(&config, cwd);
    if ready {
        println!(
            "\nNext: `truecode` starts a session, `truecode --permission-mode write` lets it edit."
        );
    } else {
        println!("\nFix the FAIL lines above, then run `truecode setup` again.");
    }
    Ok(ready)
}

/// The general reference shown by `truecode help`.
#[allow(clippy::too_many_lines)]
fn help_text(cwd: &Path) -> String {
    let mut out = String::new();
    out.push_str(
        "true-code — an agentic coding harness that shows you what it did, and what it cost.\n\n\
         START\n\
         \x20 truecode setup                 guided first-time setup: provider, key, checks\n\
         \x20 truecode                       start a session in this folder (read-only)\n\
         \x20 truecode -p \"...\"              one prompt, answer on stdout (scripts, CI)\n\
         \x20 truecode --permission-mode write  let it edit files, with confirmation\n\
         \x20 truecode --learn               ask one question after each change\n\n\
         EVERYDAY\n\
         \x20 doctor     check provider, model, key, rules and the session directory\n\
         \x20 config     show the resolved configuration and where each value came from\n\
         \x20 models     list the catalogue, or ask a gateway for its live list\n\
         \x20 auth       login / status / logout for provider keys\n\
         \x20 verify     run this project's build, test and lint commands\n\
         \x20 undo       revert the newest change true-code made in this project\n\
         \x20 learn      what you have been asked, and how it went\n\
         \x20 constraints  project rules in force, checked and unchecked\n\
         \x20 themes     list themes and show the active one\n\
         \x20 init       write a starter .truecode/constraints.toml\n\
         \x20 update     check for a newer release (--yes downloads and verifies)\n\
         \x20 logs       show recorded errors (--clear, --json, --limit N)\n\
         \x20 about      about true-code, the developer and licenses (--json)\n\x20\
         AGENTS & SESSIONS\n\
         \x20 sessions   list saved sessions (--continue, --session ID, --fork ID)\n\
         \x20 agents     list subagents available to the model\n\
         \x20 permissions [ACTION RESOURCE]  show or test .truecode/permissions.toml\n\
         \x20 pilot      TrueCode Pilot deterministic commands, safety gate and modes\n\
         \x20 route \"...\"  intent route, reason code and tool gate (--json, --corpus)\n\
         \x20 memory     governed memory: list, add, forget, decay, export, prompt\n\
         \x20 index [Q]  deterministic symbols, call graph, tests and git owners (--json)\n\
         \x20 lsp [FILE]   list local language servers or get diagnostics for a file\n\
         \x20 context    repository map and what the latest session sent to the model\n\
         \x20 report [ID] [--format md|html|json] [--out FILE]   proof report\n\
         \x20 review [BASE]  read-only review of uncommitted changes or BASE...HEAD\n\
         \x20 fix [--yes] [--dry-run] [INSTRUCTION]  rulebook first, then model repair\n\
         \x20 flight     flight recorder: list, record, show, compare, restore, replay\n\
         \x20 hub        local OpenAI-compatible endpoint on 127.0.0.1 (--port, --token)\n\
         \x20 mcp-server read-only MCP server over stdio for editors\n\
         \x20 --continue   resume the latest session; --session ID resumes; --fork ID forks\n\n\
         EXTENSIONS\n\
         \x20 skills     list skills; --install <source>, --remove <name>, --init <name> (--global)\n\
         \x20 plugins    plugins, skills, commands, hooks, MCP; install/remove/scaffold/enable/disable\n\
         \x20 mcp        check servers; list, presets, install, add, remove, enable, disable\n\
         \x20 hooks      list; test, add, install, remove (stored in settings.json)\n\
         \x20 settings   show layered settings.json sources and resolved configuration\n\
         \x20 threads    show persistent subagent threads; --session ID, --json\n\
         \x20 deploy     detect deployment providers and show the dry-run plan\n\
         \x20 labs       experimental features, off by default; enable/disable <id>\n\n\
         SLASH COMMANDS (inside a session)\n\
         \x20 /help  /model  /effort  /chats  /spent  /limit  /settings  /about\n\
         \x20 /undo  /compact  /handoff  /new  /clear  /status  /export  /init\n\
         \x20 /sessions  /logs  /quit  /agents  /context  /permissions  /lsp\n\
         \x20 /memory  /fix  /review  /report  /threads  /labs  /deploy  /hooks  /mcp\n\
         \x20 /skills  /plugins  /git\n\
         \x20 Project commands live in .truecode/commands/<name>.md (or .claude/commands) and show up in /help.\n\n\
         KEYS\n\
         \x20 Enter  send     Shift+Enter  new line     Tab  complete a slash command\n\
         \x20 ←/→ move     Ctrl+←/→ by word     Shift+←/→ select     Home/End line ends\n\
         \x20 Ctrl+A select all   Ctrl+K/U cut to end/start   Ctrl+W delete word   Delete\n\
         \x20 Ctrl+T  cycle transcript detail (compact · normal · expanded)\n\
         \x20 ↑/↓  recall earlier prompts     PgUp/PgDn, Shift+↑/↓ or wheel  scroll\n\
         \x20 y / n / a  approve, deny, or allow this tool for the session\n\
         \x20 Esc  stop a run or close a dialog     Ctrl+C  quit\n\n\
         `truecode help <topic>` shows one topic: setup, auth, mcp, skills, plugins, hooks,\n\
         rules, security, desktop, config, logs, effort, agents, permissions, lsp,\n\
         context, report, review, fix, route, memory, index, hub, mcp-server, labs,\n\
         threads, settings.\n\
         Docs: https://github.com/philppplik/true-code#readme · https://github.com/philppplik/true-code/blob/main/docs/CLI.md\n",
    );
    match tc_agent::commands::load(cwd) {
        Ok(commands) if !commands.is_empty() => {
            out.push_str("\nProject commands in this folder:\n");
            for command in &commands {
                let _ = writeln!(out, "  /{}", command.summary());
            }
        }
        _ => {}
    }
    out
}

/// One focused help topic, or `None` when the topic is unknown.
#[allow(clippy::too_many_lines)]
fn help_topic(topic: &str) -> Option<&'static str> {
    let text = match topic {
        "setup" => {
            "truecode setup\n\n\
             Walks through the first run: shows the current provider and model, lets you pick\n\
             another provider, stores a key in the system keyring (input is hidden) and then\n\
             runs `truecode doctor`. Keys are never written to the project or to config files.\n\
             Without a terminal it only reports what is missing.\n"
        }
        "auth" => {
            "truecode auth\n\n\
             truecode auth login <provider>   store a key in the system keyring (hidden input)\n\
             truecode auth status             show which providers have a key, and where from\n\
             truecode auth logout <provider>  remove a stored key\n\n\
             An environment variable always wins over the keyring. The variable names per\n\
             provider are listed in docs/INSTALL.md.\n"
        }
        "settings" => {
            "truecode settings\n\n\
             Settings merge from Claude-compatible and native JSON layers: per-device\n             ~/.claude/settings.json and true-code settings.json, then project\n             .claude/settings.json and .truecode/settings.json. `truecode settings` prints\n             which layers were found and what they configure (permissions, hooks, MCP\n             servers, plugins, labs). `truecode settings --help` is not a file editor; edit\n             the JSON or use the focused commands (hooks add, mcp install, labs enable).\n"
        }
        "mcp" => {
            "truecode mcp\n\n\
             Servers load from .mcp.json, project/global settings.json, plugins and\n\
             .truecode/mcp.toml. `truecode mcp` starts enabled servers, lists their tools\n\
             and stops them. Manage with `truecode mcp list|presets|install <preset>|\n\
             add <name> --command <exe> --arg <arg>|remove <name>|enable|disable <name>`\n\
             (add --global for the per-device settings.json). Every MCP tool call is\n\
             confirmed before it runs: the protocol's read-only hint is a server claim.\n"
        }
        "skills" => {
            "truecode skills\n\n\
             Skills are text instructions in .truecode/skills, .claude/skills,\n\
             .agents/skills, plugins and per-device skill folders. `truecode skills` lists\n\
             them, `truecode skills <name>` prints one, `truecode skills --install <dir|file|git-url>`\n\
             installs, `--remove <name>` removes and `--init <name>` scaffolds one. Add --global\n\
             for the per-device folder. Skills are text only: no scripts, no includes.\n"
        }
        "plugins" => {
            "truecode plugins\n\n\
             Discovers plugins in .truecode/plugins, .claude/plugins and per-device\n\
             folders (plugin.json or .claude-plugin/plugin.json). Each plugin can add\n\
             commands, agents, skills, hooks and MCP servers. Manage with\n\
             `truecode plugins install <folder|git-url> --name <name>`, `remove`,\n\
             `scaffold`, `enable` and `disable` (add --global for the per-device scope).\n"
        }
        "hooks" => {
            "truecode hooks\n\n\
             Hooks load from .truecode/hooks.toml, project/global settings.json and\n\
             plugins. Events: PreToolUse (exit code 2 refuses), PostToolUse, Stop,\n\
             UserPromptSubmit, SessionStart, SessionEnd, Notification, SubagentStop and\n\
             PreCompact. Hooks receive Claude-style JSON on stdin. Install your own with\n\
             `truecode hooks add <name> --event PreToolUse --command '<cmd>' [--matcher regex]\n\
             [--timeout seconds] [--global]`, test with `truecode hooks test`, remove with\n\
             `truecode hooks remove <name>`. Hooks run shell commands with your privileges.\n"
        }
        "labs" => {
            "truecode labs\n\n\
             true-code Labs holds experimental features that may be unstable or unsafe and\n\
             are not for production-critical work. They are off by default. List them with\n\
             `truecode labs`, opt in with `truecode labs enable blood` (or --global), and\n\
             opt out with `truecode labs disable blood`. Blood is early pre-alpha: we do\n\
             not limit development because of that, we adapt early and put experimental\n\
             work behind explicit opt-in. See docs/LABS.md and docs/LABS-IDEAS.md.\n"
        }
        "threads" => {
            "truecode threads\n\n\
             Subagents run in persistent threads stored under .truecode/threads/<root>.json.\n\
             `truecode threads` renders the newest tree; `truecode threads <session>` picks a\n\
             registry; `--json` prints raw state. Subagents can message parent, siblings,\n\
             children or broadcast via the `thread` tool; reports are always returned to\n\
             the parent. Built-ins: explore/reviewer (read-only), builder (write), tester\n\
             (full, capped by session mode and approvals), orchestrator. Add agents in\n\
             .truecode/agents/<name>.md or .claude/agents/<name>.md.\n"
        }
        "rules" | "constraints" => {
            "truecode constraints\n\n\
             Rules live in .truecode/constraints.toml. Checked constraints have a forbid_*\n\
             pattern and are evaluated before every change; reminders are only shown to the\n\
             model. `truecode init` writes a starter file with every rule commented out.\n"
        }
        "security" => {
            "Security model\n\n\
             Keys live in the OS keyring or the environment, never in the project. Tools are\n\
             confined to the project root. Every write shows a diff and every command asks\n\
             first; Enter never approves. MCP tools always need approval. Updates download\n\
             from GitHub releases, verify SHA-256 and keep the old binary until the swap\n\
             succeeds. See SECURITY.md in the repository.\n"
        }
        "desktop" => {
            "true-code desktop\n\n\
             A native window for Windows, macOS and Linux over the same engine, config files\n\
             and session logs as the CLI: chat, project rules, sessions with undo, providers,\n\
             themes, settings and about. Build from source with `cargo run` in\n\
             desktop/src-tauri, or install a release bundle.\n"
        }
        "config" => {
            "truecode config\n\n\
             Values come from .truecode/config.toml in the project and the user config file.\n\
             `truecode config` prints the resolved view. Provider and model are remembered\n\
             when switched with /model; themes, fonts, chat settings, the boot intro,\n\
             effort and spend limits are saved in the user config.\n"
        }
        "logs" | "errors" => {
            "truecode logs\n\n\
             true-code appends provider, agent and CLI failures to errors.jsonl in its\n\
             data directory. `truecode logs` shows the newest entries; `--json` prints\n\
             one JSON object per line, `--limit N` changes how many are shown, and\n\
             `--clear` empties the log. Keys, prompts and file contents are never logged.\n"
        }
        "effort" | "reasoning" => {
            "Effort levels\n\n\
             off, low, medium, high, ultra. One scale, mapped per provider: OpenAI gets\n\
             reasoning_effort, Anthropic and Gemini get a thinking budget. Set it with\n\
             `truecode --effort high`, `/effort high` in the TUI (saved to the user\n\
             config), or `effort = \"high\"` in config.toml. It is sent on every turn.\n"
        }
        "agents" | "subagents" => {
            "truecode agents\n\n\
             Subagents are helpers the model can call through the `subagent` tool with a\n\
             fresh context window and an optional persistent thread. Built in: explore and\n\
             reviewer (read-only), builder (write) and tester (full), plus orchestrator\n\
             (read-only tools and delegation). A subagent can never exceed the parent's\n\
             mode: a write subagent in a read-only session is clamped to read-only, and\n\
             approvals are always shared with the parent. Add your own in\n\
             .truecode/agents/<name>.md or .claude/agents/<name>.md with frontmatter\n\
             `description:`, optional `mode:` (read-only, write, full, orchestrator) and\n\
             `tools:`. Threads live in .truecode/threads/<root>.json; subagents can talk\n\
             to parent, siblings, children or broadcast via the `thread` tool, and every\n\
             result is returned to the parent inbox. In the TUI: `/agents`, `/threads`.\n"
        }
        "permissions" => {
            "truecode permissions\n\n\
             Rules live in .truecode/permissions.toml as ordered [[rules]] entries with\n\
             action (read, edit, shell, fetch, subagent), resource (glob matched against a\n\
             path, command line, URL or agent name) and effect (allow, ask, deny). Built-in\n\
             default-deny rules protect secrets/credentials, critical config and destructive\n\
             shell/git commands without configuration; they are listed first and labelled\n\
             `[built-in default]`. The last matching rule wins; unmatched actions default\n\
             to ask. Deny cannot be overridden by --yes or a session approval. Allow still\n\
             respects constraints.toml. Test one case with `truecode permissions read .env`,\n\
             or `/permissions` in the TUI.\n"
        }
        "pilot" => {
            "truecode pilot\n\n\
             TrueCode Pilot is the local deterministic desktop-agent base. `truecode pilot\n\
             \"<utterance>\"` compiles clear English/German commands without a model,\n\
             checks the mode and safety gate and prints the plan. Modes: guide (show/draw\n\
             only), assist (asks before changes), drive (executes inside the gate) and\n\
             dry-run (plan only). Use `truecode pilot repl` for a line-by-line session\n\
             with a local action ledger, `truecode pilot modes` for the mode badges and\n\
             `truecode pilot replay <recipe.json>` for a replay plan. This CLI slice\n\
             previews and records plans; OS capture, clicks, typing and shell execution\n\
             remain in the desktop runtime.\n"
        }
        "lsp" | "diagnostics" => {
            "truecode lsp\n\n\
             Local Language Server Protocol diagnostics over stdio. Nothing is downloaded.\n\
             Auto-detected on PATH: rust-analyzer, gopls, pyright-langserver,\n\
             typescript-language-server, clangd. Configure your own in .truecode/lsp.toml\n\
             with [[server]] name, command, args, extensions and optional language_id.\n\
             After an edit the agent adds diagnostics to the tool result and proof panel.\n\
             Settings: [lsp] enabled = true, timeout_ms = 6000. In the TUI: `/lsp`.\n"
        }
        "context" => {
            "truecode context\n\n\
             Shows the repository map and what the latest session put into context. The\n\
             map is built locally from source files and cached in\n\
             .truecode/cache/repo-map.json; the model can query it with the `repo_map`\n\
             tool. Settings: [context] repo_map = true, max_files = 200. In the TUI:\n\
             `/context` shows live message, tool and file counts for the current session.\n"
        }
        "report" => {
            "truecode report [SESSION]\n\n\
             Renders a proof report from the append-only session log: changed files,\n\
             verification commands with observed exit codes, approvals, rule violations,\n\
             errors, tool calls and cost, plus a verdict. Formats: md (default), html,\n\
             json via --format; write with --out FILE. Secrets are redacted again in the\n\
             output. In the TUI: `/report [md|html|json]`.\n"
        }
        "review" => {
            "truecode review [BASE]\n\n\
             Read-only review of the current diff. Without BASE it reviews uncommitted\n\
             changes against HEAD; with BASE it reviews BASE...HEAD. The harness collects\n\
             the diff, redacts secrets and sends it to the model with no tools at all, so\n\
             a review cannot edit files or run commands. It uses the `decision` role model\n\
             when [models] decision is configured. In the TUI: `/review [BASE]`.\n"
        }
        "fix" | "repair" | "rulebook" => {
            "truecode fix [--dry-run] [--yes] [INSTRUCTION]\n\nRuns the project's detected checks. First the deterministic fix rulebook maps common failures to whitelisted fixers: formatting diffs -> cargo fmt, clippy suggestions -> cargo clippy --fix, compiler suggestions -> cargo fix, ruff fixable findings -> ruff check --fix. It re-runs the checks and needs no model when the rules resolve the failure. Only remaining failures go to the bounded model repair loop ([repair] attempts, default 3). Use --dry-run to print the rulebook plan and change nothing. Deterministic fixers change files, so headless runs need --yes.\n"
        }
        "route" | "router" => {
            "truecode route [--json] [--corpus] \"<utterance>\"\n\nShows how the conservative local router classifies a prompt: fast-path action (no model), direct conversation (model without tool schemas) or project tools (model with every schema). Every decision carries a stable reason code such as fast-path-match, direct-greeting, project-path or tool-history. Project turns never drop tools. --corpus runs the built-in regression corpus and exits non-zero if a row drifts.\n"
        }
        "memory" => {
            "truecode memory [ACTION] [ARGS] [--scope project|global] [--importance 1-5]\n\nGoverned memory with explicit controls. Actions: list (default), add <text>, forget <id-or-text>, decay, export [--format md|json] [--out FILE], prompt. Entries are redacted before storage, capped at 400 per scope and decay by one importance point per 30 idle days (minimum 1). Expired importance-1 entries unused for 180 days are pruned. prompt prints the exact section and the entries left out by the budget. In the TUI: /memory.\n"
        }
        "index" | "code-index" => {
            "truecode index [QUERY] [--json] [--rebuild]\n\nDeterministic code-intelligence index without AI: symbols from the local line-based extractor, a heuristic call graph, test mapping by naming and symbol references, and git ownership from recent commits. Cached at .truecode/cache/code-index.json. Pass a file path to describe its symbols, callers, mapped tests and owners, or a word to search symbol names. The same index feeds the system prompt, the check planner and review.\n"
        }
        "hub" | "serve" => {
            "truecode hub [--port 8765] [--token TOKEN]\n\nLocal OpenAI-compatible HTTP endpoint bound to 127.0.0.1 only. GET /health, GET /v1/models, POST /v1/chat/completions (stream: true supported with SSE). Model `truecode` uses the configured model; `provider/model` routes to that provider. Optional bearer token via --token or TRUECODE_HUB_TOKEN. No shell, file or MCP tools are exposed.\n"
        }
        "mcp-server" => {
            "truecode mcp-server\n\nRead-only MCP server over stdio for editors. Newline-delimited JSON-RPC: initialize, tools/list, tools/call. Exposes read_file, list_dir, glob, grep, repo_map and lsp_diagnostics. Enforces the workspace boundary and built-in default-deny permission policy, redacts secrets and wraps suspicious output with the injection guard. No shell, edits or web fetch.\n"
        }
        _ => return None,
    };
    Some(text)
}

/// Prints the general guide or one topic.
fn print_help(topic: Option<&str>, cwd: &Path) -> anyhow::Result<()> {
    if let Some(topic) = topic {
        let Some(text) = help_topic(topic) else {
            anyhow::bail!(
                "unknown help topic `{topic}` — try one of: setup, auth, mcp, skills, plugins, hooks, rules, security, desktop, config, logs, effort, agents, permissions, lsp, context, report, review, fix, route, memory, index, hub, mcp-server, labs, threads, settings"
            );
        };
        print!("{text}");
        return Ok(());
    }
    print!("{}", help_text(cwd));
    Ok(())
}

/// Prints the recorded errors, clears the log, or prints JSON lines.
fn print_errors(clear: bool, limit: usize, json: bool) {
    if clear {
        if tc_config::errorlog::clear() {
            println!("Error log cleared.");
        } else {
            println!("Error log is already empty.");
        }
        return;
    }

    let entries = tc_config::errorlog::recent(limit);
    if json {
        for entry in entries {
            if let Ok(line) = serde_json::to_string(&entry) {
                println!("{line}");
            }
        }
        return;
    }
    if entries.is_empty() {
        println!("No errors recorded.");
        return;
    }
    for entry in entries {
        println!("{}  [{}]", entry.at, entry.scope);
        for line in entry.message.lines() {
            println!("  {line}");
        }
        if let Some(model) = entry.context.get("model").and_then(serde_json::Value::as_str) {
            println!("  model: {model}");
        }
        println!();
    }
    if let Some(path) = tc_config::errorlog::log_path() {
        println!("Log file: {}", path.display());
    }
}

/// Shortens a line for a table column on a character boundary.
fn clip_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Lists project skills, or prints one skill's instructions.
fn print_skills(cwd: &Path, show: Option<&str>) -> anyhow::Result<()> {
    let skills = tc_tools::skills::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd));

    if let Some(name) = show {
        let Some(skill) = skills.iter().find(|skill| skill.name == name) else {
            let names: Vec<&str> = skills.iter().map(|skill| skill.name.as_str()).collect();
            if names.is_empty() {
                anyhow::bail!("no skills in this project — add .truecode/skills/<name>/SKILL.md");
            }
            anyhow::bail!("unknown skill `{name}` — available: {}", names.join(", "));
        };
        println!("# {}", skill.name);
        if !skill.description.is_empty() {
            println!("\n{}", skill.description);
        }
        println!("\nFrom {}\n\n{}", skill.path, skill.body);
        return Ok(());
    }

    if skills.is_empty() {
        println!(
            "No skills in this project.\n\n\
             Add one as .truecode/skills/<name>/SKILL.md — front matter with `name` and\n\
             `description`, then the instructions. Only the descriptions stay in the prompt;\n\
             the body loads when the model asks for it with the `skill` tool."
        );
        return Ok(());
    }

    println!("{:<20} {:<46} FILE", "SKILL", "DESCRIPTION");
    for skill in &skills {
        println!(
            "{:<20} {:<46} {}",
            clip_chars(&skill.name, 20),
            clip_chars(&skill.description, 46),
            skill.path
        );
    }
    println!("\nShow one: truecode skills <name>");
    Ok(())
}

/// Lists the project's extensions in one place.
///
/// Skills, commands, hooks and MCP servers are all plain project files. Showing
/// them together makes it obvious what a checkout can ask the agent to do —
/// including the hooks and MCP servers that run code on your machine.
fn print_plugins(cwd: &Path) -> anyhow::Result<()> {
    let skills = tc_tools::skills::load_with_extra(cwd, &tc_agent::plugins::skill_dirs(cwd));
    let commands = tc_agent::commands::load(cwd)?;
    let hooks = tc_agent::HookSet::load(cwd)?;
    let mcp = load_mcp_config(cwd)?;
    let mcp_enabled = mcp.enabled().count();
    let catalog = tc_agent::plugins::discover(cwd);

    println!("Extensions in {}\n", cwd.display());

    println!("  Plugins ({} discovered)", catalog.plugins.len());
    if catalog.plugins.is_empty() {
        println!("    none");
    }
    for plugin in &catalog.plugins {
        let state = if plugin.error.is_some() {
            "error"
        } else if plugin.enabled {
            "enabled"
        } else {
            "disabled"
        };
        println!(
            "    {:<24} {:<9} {} {} (commands {}, agents {}, skills {}, hooks {}, mcp {})",
            plugin.name,
            state,
            plugin.scope,
            plugin.version,
            plugin.commands.len(),
            plugin.agents.len(),
            plugin.skill_dirs.len(),
            plugin.hook_count,
            plugin.mcp_servers.len()
        );
    }
    for warning in &catalog.warnings {
        println!("    warning: {warning}");
    }

    println!("\n  Skills ({} discovered)", skills.len());
    if skills.is_empty() {
        println!("    none");
    }
    for skill in &skills {
        println!("    {:<24} {}", skill.name, clip_chars(&skill.description, 68));
    }

    println!("\n  Commands ({} discovered)", commands.len());
    if commands.is_empty() {
        println!("    none");
    }
    for command in &commands {
        println!(
            "    {:<24} {}",
            format!("/{}", command.name),
            clip_chars(&command.description, 68)
        );
    }

    println!("\n  Hooks ({} from hooks.toml, settings.json and plugins)", hooks.iter().count());
    if hooks.is_empty() {
        println!("    none");
    }
    for hook in hooks.iter() {
        println!("    {:<24} $ {}", hook.event.label(), clip_chars(&hook.command, 68));
    }

    println!(
        "\n  MCP servers ({} configured, {} enabled, from .mcp.json, settings.json, plugins and mcp.toml)",
        mcp.servers.len(),
        mcp_enabled
    );
    if mcp.servers.is_empty() {
        println!("    none");
    }
    for (name, server) in &mcp.servers {
        let state = if server.enabled { "enabled" } else { "disabled" };
        println!("    {:<24} {:<9} {} {}", name, state, server.command, server.args.join(" "));
    }

    println!(
        "\nSkills and commands are text. Hooks and MCP servers run code with your\n\
         privileges — review them like code. Try a server with `truecode mcp`.\n\
         Show a skill with `truecode skills <name>`."
    );
    Ok(())
}

/// Starts the configured MCP servers, reports what they offer, and stops them.
///
/// Returns false if any configured server failed, so a setup check can be a CI
/// step rather than something a human has to read.
fn print_mcp(cwd: &Path) -> anyhow::Result<bool> {
    let config = load_mcp_config(cwd)?;
    if config.servers.is_empty() {
        println!(
            "No MCP servers configured.

             Add them to .{}/{} — one table per server:

               [servers.files]
               command = \"npx\"
               args = [\"-y\", \"@modelcontextprotocol/server-filesystem\", \".\"]",
            tc_config::PROJECT_DIR.trim_start_matches('.'),
            tc_mcp::config::MCP_FILE
        );
        return Ok(true);
    }

    let firewall = if Config::load(cwd).is_ok_and(|config| config.labs_enabled("mcp-firewall")) {
        match tc_mcp::McpFirewall::load(cwd) {
            Ok(firewall) => Some(firewall),
            Err(err) => {
                println!("  FAIL  firewall  {err}");
                return Ok(false);
            }
        }
    } else {
        None
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let result = runtime.block_on(tc_mcp::connect_with_firewall(&config, firewall.as_ref()));

    for (name, server) in config.enabled() {
        let tools: Vec<&str> = result
            .tools
            .iter()
            .map(|tool| tool.name())
            .filter(|id| id.starts_with(&format!("mcp__{name}__")))
            .collect();

        if let Some(failure) = result.failures.iter().find(|failure| &failure.server == name) {
            println!("  FAIL  {name}  {}", failure.detail);
        } else {
            println!("  ok    {name}  {} ({} tool(s))", server.command, tools.len());
            for tool in tools {
                println!("          {tool}");
            }
        }
    }

    let disabled = config.servers.len() - config.enabled().count();
    if disabled > 0 {
        println!(
            "
{disabled} server(s) configured but disabled."
        );
    }
    // Said once, here, rather than implied: people choose servers based on what
    // they can do, and need to know what that costs them in confirmations.
    println!(
        "
Every MCP tool call is shown for approval before it runs — the"
    );
    println!("protocol's read-only annotation is a hint from the server, not a guarantee.");

    Ok(result.failures.is_empty())
}

/// Initialises logging.
///
/// Logs go to stderr so that `truecode -p "…" > answer.md` stays pipeable, and
/// are silent unless `RUST_LOG` asks for them.
fn init_tracing(verbose: bool) {
    use tracing_subscriber::{EnvFilter, fmt};

    // `--verbose` raises our own crates only: turning on debug for every
    // dependency buries the three lines that matter under reqwest's internals.
    let fallback = if verbose {
        "warn,truecode=debug,tc_agent=debug,tc_providers=debug,tc_tools=debug,tc_config=debug"
    } else {
        "warn"
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(fallback));
    fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory as _;

    #[test]
    fn the_cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn print_mode_is_available_as_dash_p() {
        let cli = Cli::try_parse_from(["truecode", "-p", "hello"]).expect("parses");
        assert_eq!(cli.prompt.as_deref(), Some("hello"));
        assert!(cli.command.is_none());
    }

    #[test]
    fn the_model_can_be_overridden_on_the_command_line() {
        let cli =
            Cli::try_parse_from(["truecode", "--model", "openai/gpt-4.1-mini"]).expect("parses");
        assert_eq!(cli.model.as_deref(), Some("openai/gpt-4.1-mini"));
    }

    #[test]
    fn introspection_subcommands_are_reachable() {
        let cli = Cli::try_parse_from(["truecode", "models"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Models { .. })));
    }

    #[test]
    fn update_installs_only_with_yes() {
        let cli = Cli::try_parse_from(["truecode", "update"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Update { yes: false })));
        let cli = Cli::try_parse_from(["truecode", "update", "--yes"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Update { yes: true })));
    }

    #[test]
    fn about_is_available_with_json() {
        let cli = Cli::try_parse_from(["truecode", "about", "--json"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::About { json: true })));
    }

    #[test]
    fn no_arguments_means_the_interactive_tui() {
        let cli = Cli::try_parse_from(["truecode"]).expect("parses");
        assert!(cli.prompt.is_none());
        assert!(cli.command.is_none());
    }

    #[test]
    fn setup_help_skills_and_plugins_are_reachable() {
        let cli = Cli::try_parse_from(["truecode", "setup"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Setup)));
        let cli = Cli::try_parse_from(["truecode", "help"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Help { topic: None })));
        let cli = Cli::try_parse_from(["truecode", "help", "mcp"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Help { .. })));
        let cli = Cli::try_parse_from(["truecode", "skills", "review"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Skills { .. })));
        let cli = Cli::try_parse_from(["truecode", "plugins"]).expect("parses");
        assert!(matches!(cli.command, Some(Command::Plugins { .. })));
    }

    #[test]
    fn the_guide_and_topics_cover_the_main_commands() {
        let text = help_text(Path::new("."));
        for needle in ["setup", "help", "skills", "plugins", "mcp", "hooks", "doctor"] {
            assert!(text.contains(needle), "guide is missing {needle}");
        }
        for topic in [
            "setup", "auth", "mcp", "skills", "plugins", "hooks", "rules", "security", "desktop",
            "config",
        ] {
            assert!(help_topic(topic).is_some(), "missing help topic {topic}");
        }
        assert!(help_topic("nonsense").is_none());
    }

    #[test]
    fn wave_one_commands_and_flags_parse() {
        let cli = Cli::try_parse_from([
            "truecode",
            "fix",
            "--yes",
            "--permission-mode",
            "write",
            "fix tests",
        ])
        .expect("fix parses");
        assert!(cli.yes || matches!(cli.command, Some(Command::Fix { yes: true, .. })));
        assert_eq!(cli.permission_mode.as_deref(), Some("write"));
        assert!(matches!(cli.command, Some(Command::Fix { .. })));

        let cli = Cli::try_parse_from(["truecode", "--continue"]).expect("continue parses");
        assert!(cli.continue_session);
        let cli = Cli::try_parse_from(["truecode", "--session", "abc"]).expect("session parses");
        assert_eq!(cli.session.as_deref(), Some("abc"));
        let cli = Cli::try_parse_from(["truecode", "--fork", "abc"]).expect("fork parses");
        assert_eq!(cli.fork.as_deref(), Some("abc"));

        for args in [
            vec!["truecode", "sessions"],
            vec!["truecode", "agents"],
            vec!["truecode", "permissions"],
            vec!["truecode", "permissions", "edit", "docs/a.md"],
            vec!["truecode", "lsp"],
            vec!["truecode", "lsp", "src/lib.rs"],
            vec!["truecode", "context"],
            vec!["truecode", "report"],
            vec!["truecode", "report", "abc", "--format", "html", "--out", "r.html"],
            vec!["truecode", "review"],
            vec!["truecode", "review", "main"],
            vec!["truecode", "route", "fix", "my", "code"],
            vec!["truecode", "route", "--json", "hello"],
            vec!["truecode", "route", "--corpus"],
            vec!["truecode", "memory"],
            vec![
                "truecode",
                "memory",
                "add",
                "use",
                "cargo",
                "fmt",
                "--scope",
                "project",
                "--importance",
                "4",
            ],
            vec!["truecode", "memory", "export", "--format", "json", "--out", "m.json"],
            vec!["truecode", "index"],
            vec!["truecode", "index", "src/lib.rs", "--json"],
            vec!["truecode", "fix", "--dry-run"],
            vec!["truecode", "hub", "--port", "9999", "--token", "secret"],
            vec!["truecode", "mcp-server"],
        ] {
            Cli::try_parse_from(args).expect("wave one command parses");
        }
    }

    #[test]
    fn labs_threads_settings_and_extension_commands_parse() {
        for args in [
            vec!["truecode", "labs"],
            vec!["truecode", "labs", "enable", "blood"],
            vec!["truecode", "labs", "disable", "blood", "--global"],
            vec!["truecode", "threads"],
            vec!["truecode", "threads", "abc", "--json"],
            vec!["truecode", "settings"],
            vec!["truecode", "deploy"],
            vec!["truecode", "deploy", "vercel", "--dry-run"],
            vec!["truecode", "hooks"],
            vec!["truecode", "hooks", "test", "--event", "PreToolUse"],
            vec![
                "truecode",
                "hooks",
                "add",
                "fmt",
                "--event",
                "PostToolUse",
                "--command",
                "cargo fmt",
                "--matcher",
                "write_file",
                "--timeout",
                "10",
            ],
            vec!["truecode", "hooks", "remove", "fmt", "--global"],
            vec!["truecode", "mcp", "list"],
            vec!["truecode", "mcp", "presets"],
            vec!["truecode", "mcp", "install", "filesystem"],
            vec!["truecode", "mcp", "add", "demo", "--command", "npx", "--arg", "-y"],
            vec!["truecode", "mcp", "disable", "demo"],
            vec!["truecode", "plugins", "list"],
            vec!["truecode", "plugins", "install", "./p", "--name", "demo"],
            vec!["truecode", "plugins", "enable", "demo"],
            vec!["truecode", "plugins", "scaffold", "my-plugin"],
            vec!["truecode", "skills", "--install", "owner/repo", "--global"],
            vec!["truecode", "skills", "--remove", "review"],
            vec!["truecode", "skills", "--init", "my-skill"],
        ] {
            Cli::try_parse_from(args).expect("new command parses");
        }
    }

    #[test]
    fn wave_one_help_topics_exist() {
        for topic in [
            "agents",
            "permissions",
            "lsp",
            "context",
            "report",
            "review",
            "fix",
            "route",
            "memory",
            "index",
            "hub",
            "mcp-server",
            "labs",
            "threads",
            "settings",
            "hooks",
            "mcp",
            "plugins",
            "skills",
        ] {
            assert!(help_topic(topic).is_some(), "missing help topic {topic}");
        }
    }

    #[test]
    fn long_lines_are_clipped_on_a_character_boundary() {
        assert_eq!(clip_chars("short", 10), "short");
        let clipped = clip_chars("äöüäöüäöüäöü", 6);
        assert_eq!(clipped.chars().count(), 6);
        assert!(clipped.ends_with('…'));
    }
}
