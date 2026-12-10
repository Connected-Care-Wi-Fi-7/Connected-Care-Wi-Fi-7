//! Command-line entry point. Run `cc-prompt-log help` for usage.

#![forbid(unsafe_code)]

use anyhow::{Context, bail};
use cc_prompt_log::{hook::Agent, install, summary, time};
use std::io::{Read, Write};
use std::path::PathBuf;

const USAGE: &str = "usage:
  cc-prompt-log hook <claude|codex|cursor|gemini|copilot> log the prompt read from stdin (called by the agent)
  cc-prompt-log install [agent...]            register the hook for this clone (default: all agents)
  cc-prompt-log pr-summary <base> <head> [body-file]
                                              print the PR prompt summary, or the body with it spliced in";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("hook") => {
            hook(args.get(1).map(String::as_str));
            Ok(())
        }
        Some("install") => install_cmd(&args[1..]),
        Some("pr-summary") if args.len() >= 3 => pr_summary(&args[1], &args[2], args.get(3)),
        _ => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

/// Logs a prompt. Never fails and never blocks the agent: problems go to stderr.
fn hook(agent: Option<&str>) {
    let Some(agent) = agent.and_then(Agent::from_name) else {
        eprintln!("cc-prompt-log: unknown agent");
        return;
    };
    let mut payload = String::new();
    let result = std::io::stdin()
        .read_to_string(&mut payload)
        .map_err(anyhow::Error::from)
        .and_then(|_| {
            let cwd = std::env::current_dir().unwrap_or_default();
            Ok(cc_prompt_log::log_prompt(
                agent,
                &payload,
                &cwd,
                time::now(),
                std::env::var("CC_PROMPT_LOG_NAME").ok().as_deref(),
            )?)
        });
    if let Err(e) = result {
        eprintln!("cc-prompt-log: {e}");
    }
    let _ = std::io::stdout().write_all(agent.continue_output().as_bytes());
}

fn install_cmd(names: &[String]) -> anyhow::Result<()> {
    let agents: Vec<Agent> = if names.is_empty() {
        // Gemini and Copilot hooks are not installable yet.
        vec![Agent::Claude, Agent::Codex, Agent::Cursor]
    } else {
        names
            .iter()
            .map(|n| Agent::from_name(n).with_context(|| format!("unknown agent: {n}")))
            .collect::<anyhow::Result<_>>()?
    };
    let cwd = std::env::current_dir()?;
    let root = cc_prompt_log::git::toplevel(&cwd).context("run this inside the repository")?;
    let exe = std::env::current_exe()?.canonicalize()?;
    for agent in agents {
        let path = install::install(&root, &exe, agent)?;
        println!("{:<7} hook registered in {}", agent.name(), path.display());
    }
    let logs = root.join(cc_prompt_log::entry::LOG_DIR);
    if !logs.is_dir() {
        println!(
            "note: {} does not exist, so nothing will be logged here",
            logs.display()
        );
    }
    Ok(())
}

fn pr_summary(base: &str, head: &str, body: Option<&String>) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    let range = format!("{base}...{head}");
    let dir = format!("{}/", cc_prompt_log::entry::LOG_DIR);
    let Some(diff) = cc_prompt_log::git::git(
        &cwd,
        &[
            "diff",
            "--no-color",
            "--unified=0",
            "--no-renames",
            &range,
            "--",
            &dir,
        ],
    ) else {
        bail!("git diff {range} failed");
    };
    let section = summary::render(&summary::added_entries(&diff));
    match body {
        Some(file) => {
            let text = std::fs::read_to_string(PathBuf::from(file))
                .with_context(|| format!("reading {file}"))?;
            println!("{}", summary::splice(&text, &section));
        }
        None => println!("{section}"),
    }
    Ok(())
}
