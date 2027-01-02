//! `truecode pilot` — TrueCode Pilot CLI surface.
//!
//! The CLI is a deterministic preview and REPL for the `tc-pilot` engine. It
//! compiles clear utterances locally, shows the mode and safety decision and
//! records actions in a local ledger. It does not perform OS capture, desktop
//! clicks or shell execution; the runtime that does those lives behind the
//! same engine API.

#![allow(clippy::format_push_string)]

use std::io::{BufRead, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use tc_pilot::{LessonRecipe, PilotMode, PilotSession, TurnResult};

const WIDTH: usize = 80;

/// Runs the `pilot` subcommand.
pub fn run(mode_raw: &str, json: bool, words: &[String]) -> anyhow::Result<()> {
    let mode = PilotMode::parse(mode_raw).ok_or_else(|| {
        anyhow::anyhow!("unknown pilot mode `{mode_raw}` — use guide, assist, drive or dry-run")
    })?;
    let Some(first) = words.first() else {
        print_usage();
        return Ok(());
    };
    match first.as_str() {
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        "modes" => print_modes(json),
        "replay" => replay_command(&words[1..], mode, json),
        "repl" => repl(mode, json),
        _ => {
            let utterance = words.join(" ");
            let mut session = PilotSession::new(mode);
            let result = session.handle_utterance(&utterance, now_ms());
            emit_result(&result, json, false)
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
}

fn print_usage() {
    println!(
        "{}",
        wrap_text(
            "TrueCode Pilot — local deterministic base for fast commands, modes and safety.\n\n\
             USAGE:\n\
               truecode pilot [--mode guide|assist|drive|dry-run] [--json] <command...>\n\
               truecode pilot repl [--mode ...] [--json]\n\
               truecode pilot replay <recipe.json> [--mode ...] [--json]\n\
               truecode pilot modes [--json]\n\n\
             MODES:\n\
               ◎ GUIDE (cyan)    Shows and draws only; no clicks, typing or changes.\n\
               ◆ ASSIST (amber)  Proposes actions and asks before anything changes.\n\
               ▶ DRIVE (red)     Executes inside the safety gate; stop always wins.\n\
               ▷ DRY-RUN (slate) Plans only; nothing changes.\n\n\
             EXAMPLES:\n\
               truecode pilot \"scroll down\"\n\
               truecode pilot \"click row 3\" --mode drive\n\
               truecode pilot \"erklär das\" --mode guide\n\
               truecode pilot repl --mode drive\n\
               truecode pilot replay lesson.json --mode dry-run\n\n\
             The CLI previews and records plans. It does not click, capture the screen\n\
             or run shell commands; those effects belong to the desktop runtime.",
            WIDTH
        )
    );
}

fn print_modes(json: bool) -> anyhow::Result<()> {
    if json {
        let value = serde_json::to_value(
            PilotMode::ALL
                .iter()
                .map(|mode| {
                    let visual = mode.visual();
                    serde_json::json!({
                        "name": mode.name(),
                        "color": visual.color,
                        "symbol": visual.symbol,
                        "word": visual.word,
                        "badge": mode.badge(),
                        "summary": mode.summary(),
                        "capabilities": mode.capabilities(),
                    })
                })
                .collect::<Vec<_>>(),
        )?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    println!("TrueCode Pilot modes:");
    for mode in PilotMode::ALL {
        println!("  {} — {}", mode.badge(), mode.summary());
    }
    Ok(())
}

fn replay_command(args: &[String], mode: PilotMode, json: bool) -> anyhow::Result<()> {
    let Some(path) = args.first() else {
        anyhow::bail!(
            "usage: truecode pilot replay <recipe.json> [--mode guide|assist|drive|dry-run]"
        );
    };
    let raw = std::fs::read_to_string(path)
        .map_err(|err| anyhow::anyhow!("cannot read recipe `{path}`: {err}"))?;
    let recipe = LessonRecipe::from_json(&raw)
        .map_err(|err| anyhow::anyhow!("cannot load recipe `{path}`: {err}"))?;
    let plan = recipe.replay_plan(mode);
    if json {
        let value = serde_json::json!({
            "recipe": plan.recipe_title,
            "mode": plan.mode.name(),
            "badge": plan.mode.badge(),
            "steps": plan.steps,
            "assertions": plan.assertions,
            "blocked": plan.blocked,
            "executes": false,
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    println!(
        "{}",
        wrap_text(
            &format!("TrueCode Pilot replay plan — {}\n{}", plan.mode.badge(), plan.render_text()),
            WIDTH
        )
    );
    println!(
        "{}",
        wrap_text(
            "Replay is a plan only in this CLI slice; no desktop actions were executed.",
            WIDTH
        )
    );
    Ok(())
}

fn repl(mode: PilotMode, json: bool) -> anyhow::Result<()> {
    let mut session = PilotSession::new(mode);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if !json {
        println!(
            "{}",
            wrap_text(
                &format!(
                    "TrueCode Pilot REPL — {} (type `help`, `quit` or an utterance; mode switches work inline)",
                    mode.badge()
                ),
                WIDTH
            )
        );
    }
    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if matches!(trimmed, "quit" | "exit" | ":q" | "/quit") {
            break;
        }
        if matches!(trimmed, "help" | "?") {
            if json {
                println!(
                    "{}",
                    serde_json::json!({ "help": "truecode pilot repl; commands: modes, mode <guide|assist|drive|dry-run>, quit" })
                );
            } else {
                print_usage();
            }
            continue;
        }
        if trimmed == "modes" {
            print_modes(json)?;
            continue;
        }
        let result = session.handle_utterance(trimmed, now_ms());
        emit_result(&result, json, true)?;
        stdout.flush()?;
    }
    Ok(())
}

fn emit_result(result: &TurnResult, json: bool, compact: bool) -> anyhow::Result<()> {
    if json {
        let mut value = serde_json::to_value(result)?;
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "mode".to_owned(),
                serde_json::Value::String(result.mode_after.name().to_owned()),
            );
            object.insert("badge".to_owned(), serde_json::Value::String(result.mode_after.badge()));
            object.insert(
                "outcome".to_owned(),
                serde_json::Value::String(result.safety.outcome.label().to_owned()),
            );
        }
        if compact {
            println!("{}", serde_json::to_string(&value)?);
        } else {
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
        return Ok(());
    }
    let text = render_result(result, compact);
    println!("{}", wrap_text(&text, WIDTH));
    Ok(())
}

fn render_result(result: &TurnResult, compact: bool) -> String {
    let compiled = &result.compiled;
    let fast_path = if compiled.requires_model {
        format!("model needed — {}", compiled.reason)
    } else {
        format!("{} (local, no model) — {}", compiled.action.summary(), compiled.reason)
    };
    let mut out = String::new();
    if compact {
        out.push_str(&format!("[{}] {}\n", result.mode_after.badge(), result.message));
        out.push_str(&format!("  fast path: {fast_path}\n"));
        out.push_str(&format!(
            "  safety: {} — {}",
            result.safety.outcome.label(),
            result.safety.reason
        ));
        if let Some(receipt) = &result.receipt {
            out.push_str(&format!("\n  ledger: #{} {}", receipt.seq, receipt.summary));
        }
        return out;
    }
    out.push_str(&format!("TrueCode Pilot — {}\n", result.mode_after.badge()));
    out.push_str(&format!("Utterance: {}\n", compiled.utterance));
    out.push_str(&format!("Fast path: {fast_path}\n"));
    out.push_str(&format!(
        "Safety: {} — {}\n",
        result.safety.outcome.label(),
        result.safety.reason
    ));
    out.push_str(&format!("Response: {}\n", result.message));
    if let Some(receipt) = &result.receipt {
        out.push_str(&format!(
            "Ledger: #{} {} ({})\n",
            receipt.seq,
            receipt.summary,
            if receipt.undone { "undone" } else { "done" }
        ));
    } else {
        out.push_str("Ledger: no receipt\n");
    }
    if result.mode_before != result.mode_after {
        out.push_str(&format!(
            "Mode changed: {} → {}\n",
            result.mode_before.badge(),
            result.mode_after.badge()
        ));
    }
    if result.simulated {
        out.push_str("Note: CLI preview only; no OS capture, clicks or shell execution.\n");
    }
    out.trim_end().to_owned()
}

/// Wraps text to `width` characters, hard-breaking long words so lines never
/// overflow a terminal frame.
fn wrap_text(text: &str, width: usize) -> String {
    let width = width.max(20);
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        lines.extend(wrap_line(raw, width));
    }
    lines.join("\n")
}

fn wrap_line(line: &str, width: usize) -> Vec<String> {
    if line.chars().count() <= width {
        return vec![line.to_owned()];
    }
    let indent: String = line.chars().take_while(|ch| *ch == ' ').collect();
    let continuation = format!("{indent}  ");
    let cont_width = continuation.chars().count();
    let chunk_width = width.saturating_sub(cont_width).max(1);
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut current = indent;
    let mut current_width = current.chars().count();
    let mut has_word = false;
    for word in words {
        let word_width = word.chars().count();
        let pieces: Vec<String> = if word_width > chunk_width {
            hard_wrap_word(word, chunk_width)
        } else {
            vec![word.to_owned()]
        };
        for (index, piece) in pieces.iter().enumerate() {
            let piece_width = piece.chars().count();
            if has_word && current_width + 1 + piece_width > width {
                out.push(std::mem::replace(&mut current, continuation.clone()));
                current_width = cont_width;
                has_word = false;
            }
            if has_word {
                current.push(' ');
                current_width += 1;
            }
            current.push_str(piece);
            current_width += piece_width;
            has_word = true;
            if index + 1 < pieces.len() {
                out.push(std::mem::replace(&mut current, continuation.clone()));
                current_width = cont_width;
                has_word = false;
            }
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    if out.is_empty() { vec![String::new()] } else { out }
}

fn hard_wrap_word(word: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut parts = Vec::new();
    let chars: Vec<char> = word.chars().collect();
    for chunk in chars.chunks(width) {
        parts.push(chunk.iter().collect());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use tc_pilot::SafetyOutcome;

    #[test]
    fn wrap_text_keeps_lines_within_width_and_hard_breaks_long_words() {
        let long = format!("prefix {}", "x".repeat(150));
        let wrapped = wrap_text(&format!("short line\n{long}"), 40);
        for line in wrapped.lines() {
            assert!(line.chars().count() <= 40, "line too long: {line}");
        }
        assert!(wrapped.starts_with("short line\n"));
    }

    #[test]
    fn render_result_is_plain_text_with_mode_symbol_and_word() {
        let mut session = PilotSession::new(PilotMode::Drive);
        let result = session.handle_utterance("click row 3", 100);
        let text = render_result(&result, false);
        assert!(text.contains("▶ DRIVE (red)"));
        assert!(text.contains("Fast path: click row 3 (local, no model)"));
        assert!(text.contains("Safety: ALLOW"));
        assert!(text.contains("Ledger: #1 click row 3"));
        assert_eq!(result.safety.outcome, SafetyOutcome::Allow);
    }

    #[test]
    fn repl_session_handles_query_and_mode_switch() {
        let mut session = PilotSession::new(PilotMode::Drive);
        session.handle_utterance("type Hello", 1);
        let query = session.handle_utterance("what did you just do?", 2);
        assert!(query.message.contains("type `Hello`"));
        let switched = session.handle_utterance("mode guide", 3);
        assert_eq!(switched.mode_after, PilotMode::Guide);
        assert!(render_result(&switched, true).contains("[◎ GUIDE (cyan)]"));
    }
}
