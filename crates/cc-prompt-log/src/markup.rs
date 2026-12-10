//! Strips the markup that apps wrap around a member's prompt.

/// Turns that agents inject as user prompts but a member did not type.
const INJECTED: [&str; 2] = ["<task-notification>", "<local-command-caveat>"];

/// Returns the text the member wrote, or `None` when the prompt is not theirs.
///
/// Apps wrap the typed text in thread markup (`<wake>` holding `<message>`
/// elements); only messages with `from="human"`, `trust="principal"` and
/// `trigger="true"` count, so another person's message in a shared thread is
/// not logged as this member's.
/// Injected turns such as task notifications and relays give `None`. Anything
/// else is returned trimmed. Only a wrapper at the start of the prompt counts.
pub fn member_text(prompt: &str) -> Option<String> {
    let t = prompt.trim();
    if t.is_empty() || INJECTED.iter().any(|tag| t.starts_with(tag)) {
        return None;
    }
    if let Some(after) = t.strip_prefix("<relay")
        && after
            .chars()
            .next()
            .is_some_and(|c| c == '>' || c.is_whitespace())
    {
        return None;
    }
    if let Some(after) = t.strip_prefix("<wake")
        && after
            .chars()
            .next()
            .is_some_and(|c| c == '>' || c.is_whitespace())
    {
        return trigger_messages(t);
    }
    Some(t.to_string())
}

/// Joins the text of every trigger message from the principal in `wake`.
fn trigger_messages(wake: &str) -> Option<String> {
    let mut parts = Vec::new();
    let mut rest = wake;
    while let Some(i) = rest.find("<message") {
        rest = &rest[i + "<message".len()..];
        let Some(tag_end) = rest.find('>') else { break };
        let tag = &rest[..tag_end];
        let boundary = tag.chars().next().is_none_or(char::is_whitespace);
        let body = &rest[tag_end + 1..];
        let Some(close) = body.find("</message>") else {
            break;
        };
        if boundary
            && has_attr(tag, "from", "human")
            && has_attr(tag, "trust", "principal")
            && has_attr(tag, "trigger", "true")
        {
            parts.push(unescape(&body[..close]));
        }
        rest = &body[close + "</message>".len()..];
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

/// True when the start tag has `name="value"` as a whole attribute.
fn has_attr(tag: &str, name: &str, value: &str) -> bool {
    let needle = format!("{name}=\"{value}\"");
    tag.match_indices(&needle).any(|(i, _)| {
        tag[..i]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    })
}

/// Replaces the five XML entities in one pass.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let hit = [
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&amp;", '&'),
            ("&quot;", '"'),
            ("&apos;", '\''),
        ]
        .into_iter()
        .find(|(e, _)| rest.starts_with(e));
        match hit {
            Some((e, c)) => {
                out.push(c);
                rest = &rest[e.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wake(messages: &str) -> String {
        format!(
            "<wake reason=\"mention\">\n  <project id=\"p\">\n    <thread id=\"t\">\n{messages}\n    </thread>\n  </project>\n</wake>\n"
        )
    }

    fn trigger(text: &str) -> String {
        format!(
            "      <message trigger=\"true\" from=\"human\" trust=\"principal\" author-id=\"user_x\" id=\"cmsg_m\" mention=\"true\">{text}</message>"
        )
    }

    #[test]
    fn keeps_plain_prompts() {
        assert_eq!(member_text("fix the bug"), Some("fix the bug".into()));
    }

    #[test]
    fn keeps_member_text_that_mentions_tags() {
        let p = "why does <thread> break?";
        assert_eq!(member_text(p), Some(p.into()));
    }

    #[test]
    fn unwraps_app_markup() {
        assert_eq!(
            member_text(&wake(&trigger("ping 1"))),
            Some("ping 1".into())
        );
        let swapped = wake(
            "<message from=\"human\" id=\"m\" trust=\"principal\" trigger=\"true\">ping 1</message>",
        );
        assert_eq!(member_text(&swapped), Some("ping 1".into()));
    }

    #[test]
    fn ignores_earlier_context_messages() {
        let earlier = "<message from=\"human\" id=\"a\">old</message>\n<message from=\"agent\" trigger=\"true\">bot</message>";
        assert_eq!(
            member_text(&wake(&format!("{earlier}\n{}", trigger("new")))),
            Some("new".into())
        );
        assert_eq!(member_text(&wake(earlier)), None);
    }

    #[test]
    fn ignores_trigger_messages_from_other_humans() {
        let other =
            "<message trigger=\"true\" from=\"human\" trust=\"member\" id=\"o\">theirs</message>";
        assert_eq!(member_text(&wake(other)), None);
        let untrusted = "<message trigger=\"true\" from=\"human\" id=\"u\">no trust</message>";
        assert_eq!(member_text(&wake(untrusted)), None);
        assert_eq!(
            member_text(&wake(&format!("{other}\n{}", trigger("mine")))),
            Some("mine".into())
        );
    }

    #[test]
    fn joins_several_trigger_messages() {
        let two = format!("{}\n{}", trigger("one"), trigger("two"));
        assert_eq!(member_text(&wake(&two)), Some("one\ntwo".into()));
    }

    #[test]
    fn unescapes_entities() {
        assert_eq!(
            member_text(&wake(&trigger(
                "a &lt;b&gt; &amp; c &quot;d&quot; &apos;e&apos;"
            ))),
            Some("a <b> & c \"d\" 'e'".into())
        );
        assert_eq!(
            member_text(&wake(&trigger("&amp;lt; & x"))),
            Some("&lt; & x".into())
        );
    }

    #[test]
    fn relay_needs_a_tag_boundary() {
        assert_eq!(member_text("<relayfoo> x"), Some("<relayfoo> x".into()));
        assert_eq!(member_text("<relay>x</relay>"), None);
    }

    #[test]
    fn blank_prompts_are_not_text() {
        assert_eq!(member_text("  \n\t "), None);
        assert_eq!(member_text(""), None);
    }

    #[test]
    fn skips_injected_turns() {
        assert_eq!(
            member_text("<task-notification>\n<status>completed</status>\n</task-notification>"),
            None
        );
        assert_eq!(member_text("<relay from=\"other\">note</relay>"), None);
        assert_eq!(
            member_text("<local-command-caveat>Caveat</local-command-caveat>"),
            None
        );
    }
}
