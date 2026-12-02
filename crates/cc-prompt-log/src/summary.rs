//! The collapsible prompt summary written into a pull request body.

use crate::entry::{Kind, LOG_DIR, LogEntry};
use std::collections::BTreeMap;

/// Marks the start of the generated section in a pull request body.
pub const START: &str = "<!-- ai-prompts:start -->";
/// Marks the end of the generated section in a pull request body.
pub const END: &str = "<!-- ai-prompts:end -->";
/// Longest prompt shown in a table row, in characters.
pub const PROMPT_WIDTH: usize = 120;
/// Most rows shown, so the body stays under GitHub's size limit.
pub const MAX_ROWS: usize = 300;

/// Log entries added by a diff of the logs folder. Lines that are not log
/// entries, and files outside the folder, are ignored.
pub fn added_entries(diff: &str) -> Vec<LogEntry> {
    let mut in_logs = false;
    let mut out = Vec::new();
    for line in diff.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            let path = path.strip_prefix("b/").unwrap_or(path);
            in_logs = path.starts_with(&format!("{LOG_DIR}/")) && path.ends_with(".jsonl");
        } else if let Some(added) = line.strip_prefix('+')
            && in_logs
            && let Ok(entry) = serde_json::from_str::<LogEntry>(added)
        {
            out.push(entry);
        }
    }
    out
}

/// Renders the summary section, markers included.
pub fn render(entries: &[LogEntry]) -> String {
    let typed: Vec<&LogEntry> = entries.iter().filter(|e| e.kind == Kind::Prompt).collect();
    let mut per_agent: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &typed {
        *per_agent.entry(e.agent.as_str()).or_default() += 1;
    }
    let mut title = format!("🤖 AI prompts in this PR: {}", typed.len());
    if !per_agent.is_empty() {
        let parts: Vec<String> = per_agent.iter().map(|(a, n)| format!("{a} {n}")).collect();
        title.push_str(&format!(" ({})", parts.join(", ")));
    }
    let sub = entries.len() - typed.len();
    if sub > 0 {
        title.push_str(&format!(", plus {sub} subagent prompts"));
    }

    let mut out = format!("{START}\n<details>\n<summary>{title}</summary>\n\n");
    if entries.is_empty() {
        out.push_str("No prompts were logged in this PR.\n");
    } else {
        out.push_str("| Time (UTC) | Agent | Branch | Prompt |\n| --- | --- | --- | --- |\n");
        for e in entries.iter().take(MAX_ROWS) {
            let agent = match e.kind {
                Kind::Prompt => e.agent.clone(),
                Kind::Subagent => format!("{} (subagent)", e.agent),
            };
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                short_time(&e.ts),
                cell(&agent, usize::MAX),
                cell(e.branch.as_deref().unwrap_or(""), usize::MAX),
                cell(&e.prompt, PROMPT_WIDTH)
            ));
        }
        if entries.len() > MAX_ROWS {
            out.push_str(&format!(
                "\n…and {} more. See the files in `{LOG_DIR}/`.\n",
                entries.len() - MAX_ROWS
            ));
        }
    }
    out.push_str(&format!("\n</details>\n{END}"));
    out
}

/// Replaces the generated section in a pull request body, or appends it
/// when the body has no markers yet. Everything else is left as it is.
pub fn splice(body: &str, section: &str) -> String {
    if let Some(start) = body.find(START)
        && let Some(end_rel) = body[start..].find(END)
    {
        let end = start + end_rel + END.len();
        return format!("{}{section}{}", &body[..start], &body[end..]);
    }
    let trimmed = body.trim_end();
    if trimmed.is_empty() {
        section.to_string()
    } else {
        format!("{trimmed}\n\n{section}\n")
    }
}

/// `2026-12-02T11:24:03Z` becomes `2026-12-02 11:24`.
fn short_time(ts: &str) -> String {
    match ts.get(..16) {
        Some(head) => head.replacen('T', " ", 1),
        None => cell(ts, usize::MAX),
    }
}

/// Makes text safe for one markdown table cell and cuts it to `width` characters.
fn cell(text: &str, width: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut: String = flat.chars().take(width).collect();
    if flat.chars().count() > width {
        cut.push('…');
    }
    cut.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = r#"diff --git a/ai-logs/ada.jsonl b/ai-logs/ada.jsonl
--- a/ai-logs/ada.jsonl
+++ b/ai-logs/ada.jsonl
@@ -1,0 +2,3 @@
+{"ts":"2026-12-02T11:24:03Z","agent":"claude","kind":"prompt","branch":"feat/x","dirty_files":0,"prompt":"add a | b <tag>"}
+{"ts":"2026-12-02T11:25:00Z","agent":"claude","kind":"subagent","dirty_files":0,"prompt":"search"}
+not json
diff --git a/ai-logs/bo.jsonl b/ai-logs/bo.jsonl
--- /dev/null
+++ b/ai-logs/bo.jsonl
@@ -0,0 +1 @@
+{"ts":"2026-12-02T12:00:00Z","agent":"codex","kind":"prompt","dirty_files":1,"prompt":"fix"}
diff --git a/README.md b/README.md
+++ b/README.md
+{"ts":"x","agent":"claude","kind":"prompt","dirty_files":0,"prompt":"not a log"}
"#;

    #[test]
    fn reads_added_entries_from_log_files_only() {
        let e = added_entries(DIFF);
        assert_eq!(e.len(), 3);
        assert_eq!(e[2].agent, "codex");
    }

    #[test]
    fn renders_counts_and_escaped_rows() {
        let s = render(&added_entries(DIFF));
        assert!(s.starts_with(START) && s.ends_with(END));
        assert!(
            s.contains("AI prompts in this PR: 2 (claude 1, codex 1), plus 1 subagent prompts")
        );
        assert!(s.contains("| 2026-12-02 11:24 | claude | feat/x | add a \\| b &lt;tag&gt; |"));
        assert!(s.contains("| claude (subagent) |"));
    }

    #[test]
    fn renders_an_empty_summary() {
        let s = render(&[]);
        assert!(s.contains("AI prompts in this PR: 0</summary>"));
        assert!(s.contains("No prompts were logged"));
    }

    #[test]
    fn cuts_long_prompts_and_flattens_newlines() {
        let long = "word ".repeat(100);
        let c = cell(&long, PROMPT_WIDTH);
        assert_eq!(c.chars().count(), PROMPT_WIDTH + 1);
        assert!(c.ends_with('…'));
        assert_eq!(cell("a\n\nb", 10), "a b");
    }

    #[test]
    fn splices_between_markers_or_appends() {
        let old = format!("intro\n{START}\nold\n{END}\noutro");
        assert_eq!(splice(&old, "NEW"), "intro\nNEW\noutro");
        assert_eq!(splice("intro\n", "NEW"), "intro\n\nNEW\n");
        assert_eq!(splice("", "NEW"), "NEW");
        let once = splice("body", &render(&[]));
        assert_eq!(splice(&once, &render(&[])), once);
    }
}
