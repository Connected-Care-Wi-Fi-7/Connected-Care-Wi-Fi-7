//! Summarises the prompts a pull request added to the per-member logs in
//! `ai-logs/`.
//!
//! The prompts themselves are logged by `scripts/prompt-log.py`, which the
//! agents run on every prompt. CI runs `cc-prompt-log pr-summary`. See
//! `docs/PROMPT_LOGGING.md`.

#![forbid(unsafe_code)]

pub mod entry;
pub mod git;
pub mod hook;
pub mod summary;
pub mod time;
