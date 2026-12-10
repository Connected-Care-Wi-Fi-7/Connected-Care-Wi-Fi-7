//! Command-line entry point. Run `cc-prompt-log help` for usage.

#![forbid(unsafe_code)]

use anyhow::{Context, bail};
use cc_prompt_log::{hook::Agent, setup, summary, time};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "usage:
  cc-prompt-log hook <claude|codex|cursor|gemini|copilot> log the prompt read from stdin (called by the agent)
  cc-prompt-log setup                         install the binary, set git hooks, remove old install entries, run doctor
  cc-prompt-log doctor                        check that prompts will be logged in this clone
  cc-prompt-log pr-summary <base> <head> [body-file]
                                              print the PR prompt summary, or the body with it spliced in
  cc-prompt-log --version                     print the version and source fingerprint";

/// Manual steps `setup` cannot do, printed at its end.
const TRUST_STEPS: &str = "manual steps, once per clone:
  Codex:   run /hooks and choose Trust for this project's hooks
  Gemini:  trust this folder when Gemini CLI asks
  Copilot: open this folder as a trusted folder in VS Code
  restart any agent that was already open";

fn main() -> anyhow::Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("hook") => hook(args.get(1).map(String::as_str)),
        Some("setup") => return setup_cmd(),
        Some("doctor") => return doctor_cmd(&repo_root()?),
        Some("install") => {
            eprintln!("install was replaced by: cargo run -p cc-prompt-log -- setup");
            return Ok(ExitCode::FAILURE);
        }
        Some("--version") => println!("cc-prompt-log {}", cc_prompt_log::VERSION),
        Some("pr-summary") if args.len() >= 3 => pr_summary(&args[1], &args[2], args.get(3))?,
        _ => println!("{USAGE}"),
    }
    Ok(ExitCode::SUCCESS)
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

fn repo_root() -> anyhow::Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    cc_prompt_log::git::toplevel(&cwd).context("run this inside the repository")
}

/// Installs the binary, sets the git hooks path, removes old install entries
/// and runs `doctor`. Fails when a step fails or a check does not pass.
fn setup_cmd() -> anyhow::Result<ExitCode> {
    let root = repo_root()?;
    let crate_dir = root.join("crates").join("cc-prompt-log");
    run(Command::new("cargo")
        .args(["install", "--locked", "--path"])
        .arg(&crate_dir))?;
    run(Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["config", "core.hooksPath", ".githooks"]))?;
    let removed = setup::remove_legacy(&root)?;
    println!("removed {removed} old install hook entries");
    let code = doctor_cmd(&root)?;
    println!("\n{TRUST_STEPS}");
    Ok(code)
}

/// Runs a command with inherited stdio and fails unless it succeeds.
fn run(cmd: &mut Command) -> anyhow::Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("cannot run {:?}", cmd.get_program()))?;
    if !status.success() {
        bail!("{:?} failed: {status}", cmd.get_program());
    }
    Ok(())
}

/// Prints the `doctor` checks. Fails when any check does not pass.
fn doctor_cmd(root: &Path) -> anyhow::Result<ExitCode> {
    let version = path_binary_version(root);
    let name = std::env::var("CC_PROMPT_LOG_NAME").ok();
    let checks = setup::doctor(root, version.as_deref(), name.as_deref());
    for c in &checks {
        let mark = if c.ok { "ok  " } else { "FAIL" };
        println!("[{mark}] {:<13} {}", c.name, c.detail);
    }
    Ok(if checks.iter().all(|c| c.ok) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// The version printed by the `cc-prompt-log` on `PATH`, `unknown` for an old
/// build without `--version`, or `None` when there is none. The search skips
/// `<root>/target`, which `cargo run` puts on `PATH`, and does not use
/// `Command`'s own lookup, which on Windows also finds the running program.
fn path_binary_version(root: &Path) -> Option<String> {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let target = canonical(&root.join("target"));
    let file = format!("cc-prompt-log{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH")?;
    let exe = std::env::split_paths(&path)
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file() && !canonical(p).starts_with(&target))?;
    let out = Command::new(exe).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let version = text
        .trim()
        .strip_prefix("cc-prompt-log ")
        .filter(|v| out.status.success() && !v.contains(char::is_whitespace));
    Some(version.unwrap_or("unknown").to_string())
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
