//! Command-line entry point. Run `cc-prompt-log help` for usage.

#![forbid(unsafe_code)]

use anyhow::{Context, bail};
use cc_prompt_log::summary;
use std::path::PathBuf;

const USAGE: &str = "usage:
  cc-prompt-log pr-summary <base> <head> [body-file]
                                              print the PR prompt summary, or the body with it spliced in";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("pr-summary") if args.len() >= 3 => pr_summary(&args[1], &args[2], args.get(3)),
        _ => {
            println!("{USAGE}");
            Ok(())
        }
    }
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
