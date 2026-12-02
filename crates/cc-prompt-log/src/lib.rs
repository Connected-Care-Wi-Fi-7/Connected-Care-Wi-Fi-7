//! Logs AI agent prompts to per-member files in `ai-logs/`, and summarises
//! the prompts added by a pull request.
//!
//! The agents call `cc-prompt-log hook <agent>` on every prompt. The hook
//! makes no network calls and no model calls; it only reads git and appends
//! one JSON line. See `docs/PROMPT_LOGGING.md`.

#![forbid(unsafe_code)]

pub mod entry;
pub mod hook;
pub mod time;
