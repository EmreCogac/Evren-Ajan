//! Keeps a request within the model's context.
//!
//! The gateway does not report a context size, so the limit is a conservative
//! number of bytes. Trimming works on the copy that is sent: the stored
//! history, the system message and the tool definitions never change.
//!
//! Cheapest loss first: old tool output, then the arguments of old tool calls,
//! then whole old exchanges.

use std::borrow::Cow;

use serde_json::{Value, json};
use thiserror::Error;

use crate::message::Message;

/// Roughly 60 to 80 thousand tokens of Turkish text.
pub const DEFAULT_CONTEXT_BYTES: usize = 240_000;
const OVERHEAD_BYTES: usize = 16;
const REMOVED_OUTPUT: &str = "[Yer açmak için eski araç çıktısı çıkarıldı. Gerekirse yeniden oku.]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error(
    "Bu istek modele sığmayacak kadar büyük. Yeni bir sohbet başlat ya da daha küçük parçalar iste."
)]
pub struct ContextTooLarge;

fn size(message: &Message) -> usize {
    OVERHEAD_BYTES
        + match message {
            Message::System { content }
            | Message::Context { content }
            | Message::User { content } => content.len(),
            Message::Assistant {
                content,
                tool_calls,
            } => {
                content.as_ref().map_or(0, String::len)
                    + tool_calls
                        .iter()
                        .map(|call| {
                            call.id.len() + call.name.len() + call.arguments.to_string().len()
                        })
                        .sum::<usize>()
            }
            Message::Tool {
                tool_call_id,
                content,
            } => tool_call_id.len() + content.len(),
        }
}

fn total(messages: &[Message]) -> usize {
    messages.iter().map(size).sum()
}

/// The messages to send. `fixed_bytes` is what every request carries besides
/// them (the tool definitions).
pub fn fit(
    messages: &[Message],
    fixed_bytes: usize,
    limit: usize,
) -> Result<Cow<'_, [Message]>, ContextTooLarge> {
    let limit = limit.saturating_sub(fixed_bytes);
    let mut used = total(messages);
    if used <= limit {
        return Ok(Cow::Borrowed(messages));
    }
    // Trim well below the limit so the next turn does not trim again, which
    // would change the cached prefix every time.
    let target = limit / 4 * 3;
    let mut trimmed = messages.to_vec();

    // The newest tool results are what the model is working on.
    let working = trimmed
        .iter()
        .rposition(|message| matches!(message, Message::Assistant { .. }))
        .unwrap_or(trimmed.len());
    for message in &mut trimmed[..working] {
        if used <= target {
            break;
        }
        let before = size(message);
        if let Message::Tool { content, .. } = message
            && content.len() > REMOVED_OUTPUT.len()
        {
            REMOVED_OUTPUT.clone_into(content);
        }
        used -= before - size(message);
    }
    for message in &mut trimmed[..working] {
        if used <= target {
            break;
        }
        let before = size(message);
        if let Message::Assistant { tool_calls, .. } = message {
            for call in tool_calls {
                if call.arguments.to_string().len() > 200 {
                    let path = call.arguments.get("path").and_then(Value::as_str);
                    call.arguments = json!({ "path": path });
                }
            }
        }
        used -= before.saturating_sub(size(message));
    }

    // Drop whole exchanges, oldest first, so every tool result keeps its call.
    while used > target {
        let mut questions = trimmed
            .iter()
            .enumerate()
            .filter(|(_, message)| matches!(message, Message::User { .. }))
            .map(|(index, _)| index);
        let (Some(first), Some(second)) = (questions.next(), questions.next()) else {
            break;
        };
        used -= total(&trimmed[first..second]);
        trimmed.drain(first..second);
    }

    if used > limit {
        return Err(ContextTooLarge);
    }
    Ok(Cow::Owned(trimmed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::ToolCall;

    fn exchange(number: usize, output: usize) -> Vec<Message> {
        let id = format!("c{number}");
        vec![
            Message::user(format!("soru {number}")),
            Message::assistant_tool_calls(vec![ToolCall {
                id: id.clone(),
                name: "read_file".to_owned(),
                arguments: json!({"path": "a.txt"}),
            }]),
            Message::tool_result(id, "x".repeat(output)),
            Message::assistant("tamam"),
        ]
    }

    fn conversation(exchanges: usize, output: usize) -> Vec<Message> {
        let mut messages = vec![Message::system("istem")];
        for number in 0..exchanges {
            messages.extend(exchange(number, output));
        }
        messages
    }

    fn outputs(messages: &[Message]) -> Vec<usize> {
        messages
            .iter()
            .filter_map(|message| match message {
                Message::Tool { content, .. } => Some(content.len()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_small_conversation_is_sent_untouched() {
        let messages = conversation(2, 10);
        assert!(matches!(
            fit(&messages, 0, 10_000).unwrap(),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn old_tool_output_goes_first_and_the_newest_stays() {
        let messages = conversation(4, 1000);
        let sent = fit(&messages, 100, 3200).unwrap();
        assert_eq!(sent.len(), messages.len());
        assert_eq!(sent[0], messages[0]);
        let outputs = outputs(&sent);
        assert_eq!(outputs[0], REMOVED_OUTPUT.len());
        assert_eq!(outputs[3], 1000);
        assert!(total(&sent) + 100 <= 3200);
    }

    #[test]
    fn whole_exchanges_are_dropped_when_that_is_not_enough() {
        let messages = conversation(20, 500);
        let sent = fit(&messages, 0, 1500).unwrap();
        assert!(sent.len() < messages.len());
        assert_eq!(sent[0], messages[0]);
        assert!(matches!(sent[1], Message::User { .. }));
        assert_eq!(sent.last(), messages.last());
        assert!(total(&sent) <= 1500);
    }

    #[test]
    fn a_request_that_cannot_fit_is_an_error() {
        let messages = vec![Message::system("istem"), Message::user("x".repeat(5000))];
        assert_eq!(fit(&messages, 0, 1000).map(drop), Err(ContextTooLarge));
    }
}
