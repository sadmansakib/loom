//! Rewind boundary derivation shared by every rewind surface
//! (`loom rewind`, `loom chat`'s `/rewind`, and the TUI): the
//! transcript indices a fork may cut at. Kept in one place because
//! fork validity is a store-level promise, not presentation.

use crate::session::Session;

/// One row of the boundary listing: an index where a fork may cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindBoundary {
    /// Transcript index; the fork keeps `[0, index)`.
    pub index: u32,
    /// `"user"` or `"turn N"`, for listings.
    pub kind: String,
    /// First non-empty line of the item's text, capped for display.
    pub head: String,
}

/// Walks the transcript, collecting the indices a fork may cut at: every
/// user message (drop that attempt entirely) and every assistant turn
/// (drop from that turn on). Tool results never start a boundary.
#[must_use]
pub fn boundaries(session: &Session) -> Vec<RewindBoundary> {
    let mut rows = Vec::new();
    let mut turn = 0;
    for (index, item) in session.transcript.iter().enumerate() {
        // `Item` is non_exhaustive; future kinds start no boundary
        // until proven otherwise (tool results included).
        #[allow(clippy::wildcard_enum_match_arm)]
        match item {
            crate::transcript::Item::User { text } => rows.push(RewindBoundary {
                index: u32::try_from(index).unwrap_or(u32::MAX),
                kind: "user".to_owned(),
                head: head_line(text),
            }),
            crate::transcript::Item::Assistant(message) => {
                turn += 1;
                let raw = if message.content.trim().is_empty() {
                    format!("[{} tool call(s)]", message.tool_calls.len())
                } else {
                    message.content.clone()
                };
                rows.push(RewindBoundary {
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                    kind: format!("turn {turn}"),
                    head: head_line(&raw),
                });
            }
            _ => {}
        }
    }
    rows
}

/// First non-empty line of `raw`, capped to keep the table readable.
#[must_use]
pub fn head_line(raw: &str) -> String {
    let Some(first) = raw.lines().find(|line| !line.trim().is_empty()) else {
        return "(no text)".to_owned();
    };
    if first.chars().count() > 48 {
        let head: String = first.chars().take(45).collect();
        format!("{head}...")
    } else {
        first.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::SessionId;
    use crate::model::StopReason;
    use crate::transcript::{AssistantMessage, Item};

    #[test]
    fn boundaries_sit_on_user_and_assistant_items_only() {
        let mut session = Session::new(SessionId::new());
        session
            .push_item(Item::User {
                text: "fix the parser".to_owned(),
            })
            .unwrap();
        // Assistant items with tool calls must enter via `append_turn`
        // (paired results), which is also how real transcripts grow.
        session
            .append_turn(
                AssistantMessage {
                    content: String::new(),
                    reasoning: None,
                    tool_calls: vec![crate::tool_call::ToolCall {
                        id: "call-1".to_owned().try_into().unwrap(),
                        name: "search".to_owned(),
                        arguments: serde_json::json!({}).try_into().unwrap(),
                    }],
                    stop_reason: StopReason::ToolCalls,
                },
                vec![crate::transcript::ToolResult::new(
                    "call-1".to_owned().try_into().unwrap(),
                    crate::transcript::ToolStatus::Success,
                    "ok",
                    false,
                )],
            )
            .unwrap();
        session
            .push_item(Item::Assistant(AssistantMessage {
                content: "done".to_owned(),
                reasoning: None,
                tool_calls: Vec::new(),
                stop_reason: StopReason::EndTurn,
            }))
            .unwrap();
        let rows = boundaries(&session);
        let kinds: Vec<&str> = rows.iter().map(|row| row.kind.as_str()).collect();
        assert_eq!(kinds, ["user", "turn 1", "turn 2"]);
        assert_eq!(rows[0].head, "fix the parser");
        assert_eq!(rows[0].index, 0);
        // An assistant item with only tool calls still gets a boundary.
        assert_eq!(rows[1].head, "[1 tool call(s)]");
    }

    #[test]
    fn head_line_caps_long_text_at_48_chars() {
        let long = "x".repeat(60);
        let head = head_line(&long);
        assert_eq!(head.chars().count(), 48);
        assert!(head.ends_with("..."));
    }
}
