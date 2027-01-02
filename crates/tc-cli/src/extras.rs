//! CLI helpers for the router, memory governance, code index and the
//! deterministic fix rulebook.

use std::path::Path;

use anyhow::Context as _;
use tc_tools::{codeindex, memory, rulebook, verify};

/// Runs `truecode route`.
///
/// Returns `Ok(false)` when `--corpus` found a failing regression row.
pub fn route_command(prompt: &str, json: bool, corpus: bool) -> anyhow::Result<bool> {
    if corpus {
        let mut failed = 0usize;
        let mut rows = Vec::new();
        for case in tc_agent::router::corpus() {
            let decision = tc_agent::router::route(case.prompt, false, false);
            let ok = decision.kind == case.kind
                && decision.reason.id() == case.reason
                && decision.tools == case.tools;
            if !ok {
                failed += 1;
            }
            rows.push((case, decision, ok));
        }
        if json {
            let body: Vec<serde_json::Value> = rows
                .iter()
                .map(|(case, decision, ok)| {
                    serde_json::json!({
                        "prompt": case.prompt,
                        "expected": { "kind": case.kind.label(), "reason": case.reason, "tools": case.tools },
                        "actual": { "kind": decision.kind.label(), "reason": decision.reason.id(), "tools": decision.tools },
                        "ok": ok
                    })
                })
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "total": rows.len(),
                    "failed": failed,
                    "rows": body
                }))?
            );
        } else {
            for (case, decision, ok) in &rows {
                println!(
                    "{}  {:<34} expected {:<22} got {:<22} {}",
                    if *ok { "ok  " } else { "FAIL" },
                    format!("{:?}", case.prompt),
                    case.kind.label(),
                    decision.kind.label(),
                    decision.reason.id()
                );
            }
            println!(
                "\nRouter regression corpus: {}/{} rows match.",
                rows.len() - failed,
                rows.len()
            );
        }
        return Ok(failed == 0);
    }

    let prompt = prompt.trim();
    if prompt.is_empty() {
        anyhow::bail!("usage: truecode route [--json] [--corpus] \"<utterance>\"");
    }
    let decision = tc_agent::router::route(prompt, false, false);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "prompt": prompt,
                "decision": decision,
                "explanation": decision.reason.explanation()
            }))?
        );
    } else {
        print!("{}", decision.render());
    }
    Ok(true)
}

/// Runs `truecode memory`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn memory_command(
    cwd: &Path,
    action: Option<&str>,
    words: &[String],
    scope: Option<&str>,
    importance: Option<u8>,
    format: Option<&str>,
    out: Option<&Path>,
) -> anyhow::Result<()> {
    let scope = match scope {
        Some(raw) => Some(memory::MemoryScope::parse(raw).ok_or_else(|| {
            anyhow::anyhow!("unknown memory scope `{raw}` — use project or global")
        })?),
        None => None,
    };
    match action.unwrap_or("list") {
        "list" | "ls" => print!("{}", memory::render_list(cwd, scope)),
        "add" | "remember" => {
            let text = words.join(" ");
            let entry = memory::add(
                cwd,
                &text,
                scope.unwrap_or(memory::MemoryScope::Project),
                importance.unwrap_or(3),
            )
            .map_err(anyhow::Error::msg)?;
            println!(
                "Added {} [{} importance {}]: {}",
                entry.id,
                entry.scope.label(),
                entry.importance,
                entry.text.replace('\n', " ")
            );
        }
        "forget" | "remove" => {
            let query = words.join(" ");
            let forgotten = memory::forget(cwd, &query, scope).map_err(anyhow::Error::msg)?;
            if forgotten.removed.is_empty() {
                println!("No memory entries matched `{query}`.");
            } else {
                for entry in &forgotten.removed {
                    println!("Forgot {} [{}]: {}", entry.id, entry.scope.label(), entry.text);
                }
                println!(
                    "Removed {} entr{}.",
                    forgotten.removed.len(),
                    if forgotten.removed.len() == 1 { "y" } else { "ies" }
                );
            }
        }
        "decay" => {
            let scopes: Vec<memory::MemoryScope> = scope.map_or_else(
                || vec![memory::MemoryScope::Project, memory::MemoryScope::Global],
                |scope| vec![scope],
            );
            let now = chrono::Utc::now();
            let mut total = 0usize;
            for scope in scopes {
                let changes = memory::decay(cwd, scope, now, true).map_err(anyhow::Error::msg)?;
                if changes.is_empty() {
                    println!("{} memory: nothing to decay.", scope.label());
                }
                for change in changes {
                    total += 1;
                    if change.pruned {
                        println!("  pruned {} (expired; importance {})", change.id, change.before);
                    } else {
                        println!(
                            "  {} [{}] importance {} -> {}",
                            change.id,
                            scope.label(),
                            change.before,
                            change.after
                        );
                    }
                }
            }
            if total == 0 {
                println!("No memory entries needed decay.");
            }
        }
        "export" => {
            let rendered =
                memory::export(cwd, scope, format.unwrap_or("md")).map_err(anyhow::Error::msg)?;
            if let Some(path) = out {
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent)
                        .with_context(|| format!("cannot create {}", parent.display()))?;
                }
                std::fs::write(path, &rendered)
                    .with_context(|| format!("cannot write {}", path.display()))?;
                println!("Memory exported to {}", path.display());
            } else {
                print!("{rendered}");
                if !rendered.ends_with('\n') {
                    println!();
                }
            }
        }
        "prompt" => {
            let selection = memory::selection(cwd, memory::DEFAULT_PROMPT_BUDGET);
            if selection.included.is_empty() {
                println!("No governed memory entries go into the prompt.");
            } else {
                println!(
                    "Included {} entr{} in the prompt section ({} skipped by the {}-char budget).\n",
                    selection.included.len(),
                    if selection.included.len() == 1 { "y" } else { "ies" },
                    selection.skipped.len(),
                    memory::DEFAULT_PROMPT_BUDGET
                );
                print!("{}", selection.section);
                if !selection.skipped.is_empty() {
                    let ids: Vec<&str> =
                        selection.skipped.iter().map(|entry| entry.id.as_str()).collect();
                    println!("Skipped: {}", ids.join(", "));
                }
            }
        }
        other => anyhow::bail!(
            "unknown memory action `{other}` — use list, add, forget, decay, export or prompt"
        ),
    }
    Ok(())
}

/// Runs `truecode index`.
pub fn index_command(
    cwd: &Path,
    query: Option<&str>,
    json: bool,
    rebuild: bool,
) -> anyhow::Result<()> {
    if rebuild {
        let _ = std::fs::remove_file(codeindex::cache_path(cwd));
    }
    let index = codeindex::load_or_build(cwd);
    let summary = index.summary_counts();
    match query.map(str::trim).filter(|value| !value.is_empty()) {
        None => {
            if json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                print!("{}", index.render_summary());
            }
            return Ok(());
        }
        Some(raw) => {
            let clean = raw.replace('\\', "/");
            let path_like = clean.contains('/')
                || clean.contains('.')
                || index.files.iter().any(|file| file.path == clean);
            if path_like {
                if json {
                    let symbols = index.symbols_in(&clean);
                    let tests = index.tests_for(&clean);
                    let owners = index.owners_of(&clean);
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "query": clean,
                            "summary": summary,
                            "file": clean,
                            "symbols": symbols,
                            "tests": tests,
                            "owners": owners,
                            "described": index.describe_file(&clean)
                        }))?
                    );
                } else {
                    print!("{}", index.describe_file(&clean));
                }
                return Ok(());
            }
            let matches = index.search(&clean);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "query": clean,
                        "summary": summary,
                        "symbols": matches
                    }))?
                );
            } else if matches.is_empty() {
                println!(
                    "No indexed symbols match `{clean}`. Try a file path or `truecode index --rebuild`."
                );
            } else {
                for symbol in matches {
                    println!(
                        "{:<8} {:<40} {}:{}",
                        symbol.kind, symbol.name, symbol.file, symbol.line
                    );
                }
            }
        }
    }
    Ok(())
}

/// Result of the deterministic pre-pass before the model repair loop.
#[derive(Debug)]
pub enum FixPrep {
    /// All checks already pass.
    Clean,
    /// `--dry-run`: plan only, nothing changed.
    DryRun(rulebook::RulebookPlan),
    /// Fixers matched, but changes were not approved (`--yes` missing).
    NeedsApproval(rulebook::RulebookPlan),
    /// Fixers were applied (or none matched); `checks_passed` says whether the
    /// re-run is green now.
    Applied(FixOutcome),
}

/// Deterministic fix pass outcome.
#[derive(Debug)]
pub struct FixOutcome {
    /// The plan that was built.
    pub plan: rulebook::RulebookPlan,
    /// Fixer results that ran.
    pub applied: Vec<rulebook::FixResult>,
    /// Failing checks that remain, if any.
    pub residual: Vec<verify::CommandOutcome>,
    /// Whether the re-run passed.
    pub checks_passed: bool,
}

/// Runs the deterministic fixer pre-pass for `truecode fix`.
///
/// Checks run cheapest first and stop at the first failure, matching
/// `truecode verify`. When `dry_run` is false and `allow_changes` is true, the
/// whitelisted fixers run once and the checks are re-run.
pub fn prepare_fix(cwd: &Path, dry_run: bool, allow_changes: bool) -> anyhow::Result<FixPrep> {
    let Some(profile) = verify::detect(cwd) else {
        anyhow::bail!(
            "no recognised project in {} — expected one of Cargo.toml, go.mod, pyproject.toml or package.json",
            cwd.display()
        );
    };
    let mut outcomes = Vec::new();
    let mut all_passed = true;
    for check in profile.checks {
        let outcome = verify::run_command(cwd, check.command).map_err(anyhow::Error::msg)?;
        let passed = outcome.passed;
        outcomes.push(outcome);
        if !passed {
            all_passed = false;
            break;
        }
    }
    if all_passed {
        return Ok(FixPrep::Clean);
    }
    let plan = rulebook::plan(&outcomes);
    if dry_run {
        return Ok(FixPrep::DryRun(plan));
    }
    if plan.has_steps() && !allow_changes {
        return Ok(FixPrep::NeedsApproval(plan));
    }
    if !plan.has_steps() {
        return Ok(FixPrep::Applied(FixOutcome {
            plan,
            applied: Vec::new(),
            residual: outcomes,
            checks_passed: false,
        }));
    }
    let applied = rulebook::apply(cwd, &plan);
    let residual = verify::run_checks(cwd).map_err(anyhow::Error::msg)?;
    let checks_passed = residual.iter().all(verify::CommandOutcome::is_passed);
    let residual = if checks_passed { Vec::new() } else { residual };
    Ok(FixPrep::Applied(FixOutcome { plan, applied, residual, checks_passed }))
}
