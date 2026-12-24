//! Puts streamed tool call fragments back together.
//!
//! A model streams a tool call in pieces: the `id` and `name` usually come in
//! the first fragment and the JSON `arguments` text arrives in many small
//! parts, possibly for several calls at once. [`collect_turn`] merges the
//! fragments by the server's call index while driving that same stream to its end.
//!
//! The rules are strict because the result is what the agent will execute:
//! - A call is returned only when it has an `id`, a `name` and arguments that
//!   form one complete JSON object. Nothing partial is ever returned.
//! - The turn counts as complete only after the `[DONE]` sentinel *and* a
//!   known `finish_reason`. A cut-off, timed-out or truncated stream returns
//!   an error and no calls, even when some calls looked complete.
//! - Calls are returned in `index` order, whatever order the fragments came
//!   in. Indexes must run 0, 1, 2, ... without gaps and ids must be unique.
//! - Tool calls only count when the model finished with `tool_calls`. Calls
//!   next to any other finish reason are refused, not guessed at.
//! - Counts and sizes are limited, see the `MAX_*` constants.
//!
//! This module only assembles; it never runs a tool or touches the network.
//! No `Debug` or error output contains call ids, names or arguments.

use std::{collections::BTreeMap, collections::HashSet, fmt};

use serde_json::Value;
use thiserror::Error;

use crate::chat::{ChatDelta, ChatError, ChatStream, ChatToolCall};

/// Most distinct tool calls accepted in one model turn.
pub const MAX_TOOL_CALLS: usize = 32;
/// Longest accepted call id.
pub const MAX_ID_BYTES: usize = 256;
/// Longest accepted tool name.
pub const MAX_NAME_BYTES: usize = 128;
/// Most argument bytes accepted for one call.
pub const MAX_ARGUMENT_BYTES: usize = 1024 * 1024;
/// Most argument bytes accepted for all calls of one turn together.
pub const MAX_TOTAL_ARGUMENT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ToolCallError {
    /// The stream itself failed or ended early.
    #[error(transparent)]
    Stream(#[from] ChatError),
    /// The stream did not reach its `[DONE]` sentinel.
    #[error("tool calls are not complete: the stream did not finish")]
    Incomplete,
    /// The stream finished without any `finish_reason`.
    #[error("the stream ended without a finish reason")]
    MissingFinishReason,
    /// The `finish_reason` is not one this client knows.
    #[error("the finish reason is not known")]
    UnknownFinishReason,
    /// Two different finish reasons arrived.
    #[error("the stream gave conflicting finish reasons")]
    ConflictingFinishReason,
    /// Tool call fragments arrived after the finish reason.
    #[error("tool call fragments arrived after the end of the answer")]
    FragmentAfterFinish,
    /// The model finished with `tool_calls` but sent none.
    #[error("the finish reason names tool calls but none were sent")]
    NoCalls,
    /// Tool calls came with a finish reason other than `tool_calls`.
    #[error("tool calls came with a finish reason that does not allow them")]
    UnexpectedFinish,
    /// The answer was cut off by a length limit while calls were being sent.
    #[error("the answer was cut off in the middle of tool calls")]
    Truncated,
    /// More calls, or a higher index, than [`MAX_TOOL_CALLS`] allows.
    #[error("too many tool calls")]
    TooManyCalls,
    /// The calls do not use the indexes 0, 1, 2, ... one after the other.
    #[error("a tool call is missing")]
    MissingCall,
    #[error("a tool call has no id")]
    MissingId,
    #[error("a tool call has no name")]
    MissingName,
    #[error("a tool call has no arguments")]
    MissingArguments,
    /// An id that is empty, too long, or has spaces or control characters.
    #[error("a tool call id is not valid")]
    InvalidId,
    /// A name that is too long, or has spaces or control characters.
    #[error("a tool name is not valid")]
    InvalidName,
    #[error("a tool call changed its id")]
    ConflictingId,
    #[error("a tool call changed its name")]
    ConflictingName,
    #[error("two tool calls share an id")]
    DuplicateId,
    #[error("tool call arguments are too large")]
    ArgumentsTooLarge,
    /// The arguments are not one complete JSON object.
    #[error("tool call arguments are not a valid JSON object")]
    InvalidArguments,
}

impl ToolCallError {
    /// Returns a short, plain Turkish message that is safe to show to a user.
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Stream(error) => error.user_message(),
            Self::Incomplete | Self::MissingFinishReason | Self::Truncated => {
                "Modelin yanıtı yarım kaldı. Hiçbir işlem yapılmadı; lütfen tekrar deneyin."
            }
            _ => {
                "Modelin gönderdiği araç isteği eksik veya bozuk geldi. Hiçbir işlem yapılmadı; lütfen tekrar deneyin."
            }
        }
    }
}

/// Why the model stopped, for a finish reason this client understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinishKind {
    /// `tool_calls`: the model wants tools run.
    ToolCalls,
    /// `stop`: a normal end of the answer.
    Stop,
    /// `length`: the token limit cut the answer off.
    Length,
    /// `content_filter`: the gateway stopped the answer.
    ContentFilter,
}

impl FinishKind {
    fn parse(reason: &str) -> Result<Self, ToolCallError> {
        match reason {
            "tool_calls" => Ok(Self::ToolCalls),
            "stop" => Ok(Self::Stop),
            "length" => Ok(Self::Length),
            "content_filter" => Ok(Self::ContentFilter),
            _ => Err(ToolCallError::UnknownFinishReason),
        }
    }
}

/// One complete, well-formed tool call. It is not run or approved yet.
#[derive(Clone, PartialEq)]
pub struct ToolCall {
    id: String,
    name: String,
    arguments_text: String,
    arguments: Value,
}

impl ToolCall {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The arguments, always a JSON object.
    pub fn arguments(&self) -> &Value {
        &self.arguments
    }

    /// The arguments exactly as the model sent them.
    pub fn arguments_text(&self) -> &str {
        &self.arguments_text
    }

    /// The form needed to put the call back into the conversation history.
    pub fn into_chat_tool_call(self) -> ChatToolCall {
        ChatToolCall {
            id: self.id,
            name: self.name,
            arguments: self.arguments_text,
        }
    }
}

impl fmt::Debug for ToolCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolCall")
            .field("arguments_len", &self.arguments_text.len())
            .finish_non_exhaustive()
    }
}

/// The tool calls of one finished model turn.
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledTurn {
    /// In `index` order. Only filled when `finish` is [`FinishKind::ToolCalls`].
    pub calls: Vec<ToolCall>,
    pub finish: FinishKind,
}

#[derive(Default)]
struct Partial {
    id: Option<String>,
    name: Option<String>,
    arguments: Option<String>,
}

/// Collects the tool call fragments of one model turn.
///
/// After the first error the assembler stays failed: every later call returns
/// the same error and no call is ever handed out.
#[derive(Default)]
struct ToolCallAssembler {
    calls: BTreeMap<u32, Partial>,
    total_argument_bytes: usize,
    finish: Option<FinishKind>,
    failed: Option<ToolCallError>,
}

impl ToolCallAssembler {
    fn new() -> Self {
        Self::default()
    }

    /// Takes in the tool call fragments and finish reason of one chunk.
    /// Content and reasoning text is not looked at.
    fn push(&mut self, delta: &ChatDelta) -> Result<(), ToolCallError> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let result = self.apply(delta);
        if let Err(error) = &result {
            self.failed = Some(error.clone());
            self.calls.clear();
        }
        result
    }

    /// Ends the turn. `stream` must be the stream the deltas came from; only
    /// one that has read `[DONE]` counts as finished.
    fn finish(self, stream: &ChatStream) -> Result<AssembledTurn, ToolCallError> {
        self.finish_with(stream.is_done())
    }

    fn apply(&mut self, delta: &ChatDelta) -> Result<(), ToolCallError> {
        if !delta.tool_calls.is_empty() && self.finish.is_some() {
            return Err(ToolCallError::FragmentAfterFinish);
        }

        for fragment in &delta.tool_calls {
            if usize::try_from(fragment.index).map_or(true, |index| index >= MAX_TOOL_CALLS) {
                return Err(ToolCallError::TooManyCalls);
            }
            let call = self.calls.entry(fragment.index).or_default();

            if let Some(id) = fragment.id.as_deref().filter(|id| !id.is_empty()) {
                check_token(id, MAX_ID_BYTES).map_err(|()| ToolCallError::InvalidId)?;
                match &call.id {
                    Some(known) if known != id => return Err(ToolCallError::ConflictingId),
                    Some(_) => {}
                    None => call.id = Some(id.to_owned()),
                }
            }

            if let Some(name) = fragment.name.as_deref().filter(|name| !name.is_empty()) {
                check_token(name, MAX_NAME_BYTES).map_err(|()| ToolCallError::InvalidName)?;
                match &call.name {
                    Some(known) if known != name => return Err(ToolCallError::ConflictingName),
                    Some(_) => {}
                    None => call.name = Some(name.to_owned()),
                }
            }

            if let Some(part) = fragment
                .arguments
                .as_deref()
                .filter(|part| !part.is_empty())
            {
                let collected = call.arguments.get_or_insert_with(String::new);
                let call_total = collected.len().saturating_add(part.len());
                self.total_argument_bytes = self.total_argument_bytes.saturating_add(part.len());
                if call_total > MAX_ARGUMENT_BYTES
                    || self.total_argument_bytes > MAX_TOTAL_ARGUMENT_BYTES
                {
                    return Err(ToolCallError::ArgumentsTooLarge);
                }
                collected.push_str(part);
            }
        }

        if let Some(reason) = delta.finish_reason.as_deref() {
            let kind = FinishKind::parse(reason)?;
            match self.finish {
                Some(known) if known != kind => {
                    return Err(ToolCallError::ConflictingFinishReason);
                }
                Some(_) => {}
                None => self.finish = Some(kind),
            }
        }
        Ok(())
    }

    fn finish_with(self, stream_done: bool) -> Result<AssembledTurn, ToolCallError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if !stream_done {
            return Err(ToolCallError::Incomplete);
        }
        let finish = self.finish.ok_or(ToolCallError::MissingFinishReason)?;

        match finish {
            FinishKind::ToolCalls => {
                if self.calls.is_empty() {
                    return Err(ToolCallError::NoCalls);
                }
                Ok(AssembledTurn {
                    calls: build_calls(self.calls)?,
                    finish,
                })
            }
            _ if !self.calls.is_empty() => Err(match finish {
                FinishKind::Length => ToolCallError::Truncated,
                _ => ToolCallError::UnexpectedFinish,
            }),
            _ => Ok(AssembledTurn {
                calls: Vec::new(),
                finish,
            }),
        }
    }
}

impl fmt::Debug for ToolCallAssembler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolCallAssembler")
            .field("calls", &self.calls.len())
            .field("argument_bytes", &self.total_argument_bytes)
            .field("finished", &self.finish.is_some())
            .field("failed", &self.failed.is_some())
            .finish()
    }
}

/// Reads the stream to its end and returns the tool calls of the turn.
///
/// Returns calls only when the stream ended with `[DONE]` and a valid finish
/// reason. On any error no call is returned and the stream is dropped by the
/// caller, which closes the connection.
pub async fn collect_turn(stream: &mut ChatStream) -> Result<AssembledTurn, ToolCallError> {
    collect_turn_with(stream, |_| {}).await
}

/// Like [`collect_turn`], also showing every chunk to `observe` as it arrives,
/// so text can be displayed while the calls are still being assembled.
pub async fn collect_turn_with(
    stream: &mut ChatStream,
    mut observe: impl FnMut(&ChatDelta),
) -> Result<AssembledTurn, ToolCallError> {
    let mut assembler = ToolCallAssembler::new();
    while let Some(delta) = stream.next_delta().await? {
        observe(&delta);
        assembler.push(&delta)?;
    }
    assembler.finish(stream)
}

/// An id or name: not empty, within `max_bytes`, no spaces or control chars.
fn check_token(text: &str, max_bytes: usize) -> Result<(), ()> {
    if text.is_empty()
        || text.len() > max_bytes
        || text.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(());
    }
    Ok(())
}

fn build_calls(partials: BTreeMap<u32, Partial>) -> Result<Vec<ToolCall>, ToolCallError> {
    let mut seen_ids = HashSet::new();
    let mut calls = Vec::with_capacity(partials.len());

    for (position, (index, partial)) in partials.into_iter().enumerate() {
        if usize::try_from(index) != Ok(position) {
            return Err(ToolCallError::MissingCall);
        }
        let id = partial.id.ok_or(ToolCallError::MissingId)?;
        let name = partial.name.ok_or(ToolCallError::MissingName)?;
        let arguments_text = partial.arguments.ok_or(ToolCallError::MissingArguments)?;

        let arguments: Value =
            serde_json::from_str(&arguments_text).map_err(|_| ToolCallError::InvalidArguments)?;
        if !arguments.is_object() {
            return Err(ToolCallError::InvalidArguments);
        }
        if !seen_ids.insert(id.clone()) {
            return Err(ToolCallError::DuplicateId);
        }
        calls.push(ToolCall {
            id,
            name,
            arguments_text,
            arguments,
        });
    }
    Ok(calls)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::auth::ApiKey;
    use crate::chat::{ChatMessage, ChatRequest, ToolCallDelta};
    use crate::client::EvrenClient;
    use crate::transport::test_support::{ScriptedTransport, Step};

    fn frag(index: u32, id: Option<&str>, name: Option<&str>, args: Option<&str>) -> ToolCallDelta {
        ToolCallDelta {
            index,
            id: id.map(str::to_owned),
            name: name.map(str::to_owned),
            arguments: args.map(str::to_owned),
        }
    }

    fn calls_delta(tool_calls: Vec<ToolCallDelta>) -> ChatDelta {
        ChatDelta {
            tool_calls,
            ..ChatDelta::default()
        }
    }

    fn finish_delta(reason: &str) -> ChatDelta {
        ChatDelta {
            finish_reason: Some(reason.to_owned()),
            ..ChatDelta::default()
        }
    }

    /// Pushes every delta, then ends the turn as if `[DONE]` had arrived.
    fn assemble(deltas: Vec<ChatDelta>) -> Result<AssembledTurn, ToolCallError> {
        let mut assembler = ToolCallAssembler::new();
        for delta in &deltas {
            assembler.push(delta)?;
        }
        assembler.finish_with(true)
    }

    fn with_finish(mut deltas: Vec<ChatDelta>) -> Vec<ChatDelta> {
        deltas.push(finish_delta("tool_calls"));
        deltas
    }

    fn one_call(args: &str) -> Vec<ChatDelta> {
        with_finish(vec![calls_delta(vec![frag(
            0,
            Some("call_1"),
            Some("read"),
            Some(args),
        )])])
    }

    fn error_of(deltas: Vec<ChatDelta>) -> ToolCallError {
        assemble(deltas).expect_err("assembly should fail")
    }

    #[test]
    fn joins_argument_fragments_of_one_call() {
        let turn = assemble(with_finish(vec![
            calls_delta(vec![frag(0, Some("call_1"), Some("read"), None)]),
            calls_delta(vec![frag(0, None, None, Some("{\"pa"))]),
            calls_delta(vec![frag(0, None, None, Some("th\":\"a/b"))]),
            calls_delta(vec![frag(0, None, None, Some(".txt\"}"))]),
        ]))
        .expect("complete call");

        assert_eq!(turn.finish, FinishKind::ToolCalls);
        assert_eq!(turn.calls.len(), 1);
        let call = &turn.calls[0];
        assert_eq!(call.id(), "call_1");
        assert_eq!(call.name(), "read");
        assert_eq!(call.arguments_text(), "{\"path\":\"a/b.txt\"}");
        assert_eq!(call.arguments(), &json!({ "path": "a/b.txt" }));
    }

    #[test]
    fn keeps_non_ascii_arguments_intact() {
        let turn = assemble(with_finish(vec![
            calls_delta(vec![frag(
                0,
                Some("c"),
                Some("write"),
                Some("{\"metin\":\"Şeker "),
            )]),
            calls_delta(vec![frag(0, None, None, Some("ğüıöç 🙂\"}"))]),
        ]))
        .unwrap();
        assert_eq!(
            turn.calls[0].arguments(),
            &json!({ "metin": "Şeker ğüıöç 🙂" })
        );
    }

    #[test]
    fn several_calls_interleave_and_come_back_in_index_order() {
        let turn = assemble(with_finish(vec![
            calls_delta(vec![
                frag(1, Some("call_b"), Some("list"), Some("{\"dir\"")),
                frag(0, Some("call_a"), Some("read"), Some("{\"p\":")),
            ]),
            calls_delta(vec![frag(0, None, None, Some("1}"))]),
            calls_delta(vec![frag(1, None, None, Some(":\".\"}"))]),
            calls_delta(vec![frag(2, Some("call_c"), Some("grep"), Some("{}"))]),
        ]))
        .unwrap();

        let ids: Vec<_> = turn.calls.iter().map(ToolCall::id).collect();
        assert_eq!(ids, ["call_a", "call_b", "call_c"]);
        assert_eq!(turn.calls[0].arguments(), &json!({ "p": 1 }));
        assert_eq!(turn.calls[1].arguments(), &json!({ "dir": "." }));
    }

    #[test]
    fn arrival_order_does_not_change_the_result() {
        let first = frag(0, Some("a"), Some("read"), Some("{}"));
        let second = frag(1, Some("b"), Some("list"), Some("{}"));
        let forward = assemble(with_finish(vec![calls_delta(vec![
            first.clone(),
            second.clone(),
        ])]))
        .unwrap();
        let backward = assemble(with_finish(vec![
            calls_delta(vec![second]),
            calls_delta(vec![first]),
        ]))
        .unwrap();
        assert_eq!(forward, backward);
    }

    #[test]
    fn repeated_identical_id_and_name_are_accepted() {
        let turn = assemble(with_finish(vec![
            calls_delta(vec![frag(0, Some("c"), Some("read"), Some("{"))]),
            calls_delta(vec![frag(0, Some("c"), Some("read"), Some("}"))]),
        ]))
        .unwrap();
        assert_eq!(turn.calls[0].arguments_text(), "{}");
    }

    #[test]
    fn finish_reason_may_share_a_chunk_with_the_last_fragment() {
        let mut last = calls_delta(vec![frag(0, Some("c"), Some("read"), Some("{}"))]);
        last.finish_reason = Some("tool_calls".to_owned());
        let turn = assemble(vec![last]).unwrap();
        assert_eq!(turn.calls.len(), 1);
    }

    #[test]
    fn content_and_reasoning_are_ignored() {
        let text = ChatDelta {
            content: Some("Bakıyorum".to_owned()),
            reasoning: Some("düşünce".to_owned()),
            ..ChatDelta::default()
        };
        let mut deltas = vec![text];
        deltas.extend(one_call("{}"));
        assert_eq!(assemble(deltas).unwrap().calls.len(), 1);
    }

    #[test]
    fn missing_id_name_or_arguments_is_an_error_not_a_call() {
        let no_id = with_finish(vec![calls_delta(vec![frag(
            0,
            None,
            Some("read"),
            Some("{}"),
        )])]);
        let no_name = with_finish(vec![calls_delta(vec![frag(
            0,
            Some("c"),
            None,
            Some("{}"),
        )])]);
        let no_args = with_finish(vec![calls_delta(vec![frag(
            0,
            Some("c"),
            Some("read"),
            None,
        )])]);
        let empty_args = with_finish(vec![calls_delta(vec![frag(
            0,
            Some("c"),
            Some("read"),
            Some(""),
        )])]);
        assert_eq!(error_of(no_id), ToolCallError::MissingId);
        assert_eq!(error_of(no_name), ToolCallError::MissingName);
        assert_eq!(error_of(no_args), ToolCallError::MissingArguments);
        assert_eq!(error_of(empty_args), ToolCallError::MissingArguments);
    }

    #[test]
    fn one_incomplete_call_spoils_the_whole_turn() {
        let deltas = with_finish(vec![calls_delta(vec![
            frag(0, Some("a"), Some("read"), Some("{}")),
            frag(1, Some("b"), Some("write"), Some("{\"path\":")),
        ])]);
        assert_eq!(error_of(deltas), ToolCallError::InvalidArguments);
    }

    #[test]
    fn broken_or_non_object_arguments_are_refused() {
        for bad in [
            "{\"a\":",
            "{\"a\":1}{\"b\":2}",
            "{\"a\":1} x",
            "[1]",
            "\"text\"",
            "null",
            "12",
            "not json",
            "{'a':1}",
        ] {
            assert_eq!(
                error_of(one_call(bad)),
                ToolCallError::InvalidArguments,
                "arguments {bad:?}"
            );
        }
    }

    #[test]
    fn empty_object_arguments_are_a_valid_call() {
        let turn = assemble(one_call("{}")).unwrap();
        assert_eq!(turn.calls[0].arguments(), &json!({}));
    }

    #[test]
    fn conflicting_ids_names_and_duplicates_are_refused() {
        let id_change = with_finish(vec![
            calls_delta(vec![frag(0, Some("a"), Some("read"), Some("{"))]),
            calls_delta(vec![frag(0, Some("b"), None, Some("}"))]),
        ]);
        assert_eq!(error_of(id_change), ToolCallError::ConflictingId);

        let name_change = with_finish(vec![
            calls_delta(vec![frag(0, Some("a"), Some("read"), Some("{"))]),
            calls_delta(vec![frag(0, None, Some("write"), Some("}"))]),
        ]);
        assert_eq!(error_of(name_change), ToolCallError::ConflictingName);

        let shared_id = with_finish(vec![calls_delta(vec![
            frag(0, Some("same"), Some("read"), Some("{}")),
            frag(1, Some("same"), Some("write"), Some("{}")),
        ])]);
        assert_eq!(error_of(shared_id), ToolCallError::DuplicateId);
    }

    #[test]
    fn invalid_ids_and_names_are_refused() {
        let long_id = "x".repeat(MAX_ID_BYTES + 1);
        let long_name = "x".repeat(MAX_NAME_BYTES + 1);
        for id in [long_id.as_str(), "has space", "tab\t", "new\nline"] {
            let deltas = vec![calls_delta(vec![frag(
                0,
                Some(id),
                Some("read"),
                Some("{}"),
            )])];
            assert_eq!(error_of(deltas), ToolCallError::InvalidId, "id {id:?}");
        }
        for name in [long_name.as_str(), "two words", "nul\0"] {
            let deltas = vec![calls_delta(vec![frag(
                0,
                Some("c"),
                Some(name),
                Some("{}"),
            )])];
            assert_eq!(
                error_of(deltas),
                ToolCallError::InvalidName,
                "name {name:?}"
            );
        }

        let max_id = "x".repeat(MAX_ID_BYTES);
        let ok = with_finish(vec![calls_delta(vec![frag(
            0,
            Some(&max_id),
            Some("read"),
            Some("{}"),
        )])]);
        assert!(assemble(ok).is_ok());
    }

    #[test]
    fn too_many_calls_or_a_far_index_are_refused() {
        let far = frag(
            u32::try_from(MAX_TOOL_CALLS).unwrap(),
            Some("c"),
            Some("read"),
            Some("{}"),
        );
        assert_eq!(
            error_of(vec![calls_delta(vec![far])]),
            ToolCallError::TooManyCalls
        );
        let huge = frag(u32::MAX, Some("c"), Some("read"), Some("{}"));
        assert_eq!(
            error_of(vec![calls_delta(vec![huge])]),
            ToolCallError::TooManyCalls
        );

        let all: Vec<_> = (0..MAX_TOOL_CALLS)
            .map(|index| {
                let id = format!("c{index}");
                frag(
                    u32::try_from(index).unwrap(),
                    Some(&id),
                    Some("read"),
                    Some("{}"),
                )
            })
            .collect();
        let turn = assemble(with_finish(vec![calls_delta(all)])).unwrap();
        assert_eq!(turn.calls.len(), MAX_TOOL_CALLS);
    }

    #[test]
    fn a_gap_in_the_indexes_means_a_lost_call() {
        let skipped_zero = with_finish(vec![calls_delta(vec![frag(
            1,
            Some("b"),
            Some("read"),
            Some("{}"),
        )])]);
        assert_eq!(error_of(skipped_zero), ToolCallError::MissingCall);

        let hole = with_finish(vec![calls_delta(vec![
            frag(0, Some("a"), Some("read"), Some("{}")),
            frag(2, Some("c"), Some("read"), Some("{}")),
        ])]);
        assert_eq!(error_of(hole), ToolCallError::MissingCall);
    }

    #[test]
    fn oversized_arguments_are_refused_per_call_and_in_total() {
        let big = "a".repeat(MAX_ARGUMENT_BYTES / 2 + 1);
        let per_call = vec![
            calls_delta(vec![frag(0, Some("c"), Some("read"), Some(&big))]),
            calls_delta(vec![frag(0, None, None, Some(&big))]),
        ];
        assert_eq!(error_of(per_call), ToolCallError::ArgumentsTooLarge);

        let chunk = "a".repeat(MAX_ARGUMENT_BYTES);
        let calls_each_at_limit: Vec<_> = (0..5u32)
            .map(|index| {
                let id = format!("c{index}");
                frag(index, Some(&id), Some("read"), Some(&chunk))
            })
            .collect();
        assert_eq!(
            error_of(vec![calls_delta(calls_each_at_limit)]),
            ToolCallError::ArgumentsTooLarge
        );
    }

    #[test]
    fn arguments_exactly_at_the_limit_pass_size_checks() {
        let mut text = String::from("{\"a\":\"");
        text.push_str(&"x".repeat(MAX_ARGUMENT_BYTES - text.len() - 2));
        text.push_str("\"}");
        assert_eq!(text.len(), MAX_ARGUMENT_BYTES);
        assert!(assemble(one_call(&text)).is_ok());
    }

    #[test]
    fn the_turn_needs_a_known_finish_reason() {
        let fragments = calls_delta(vec![frag(0, Some("c"), Some("read"), Some("{}"))]);
        assert_eq!(
            error_of(vec![fragments.clone()]),
            ToolCallError::MissingFinishReason
        );
        assert_eq!(
            error_of(vec![fragments.clone(), finish_delta("tool_use")]),
            ToolCallError::UnknownFinishReason
        );
        assert_eq!(
            error_of(vec![
                fragments,
                finish_delta("tool_calls"),
                finish_delta("stop")
            ]),
            ToolCallError::ConflictingFinishReason
        );
    }

    #[test]
    fn repeating_the_same_finish_reason_is_harmless() {
        let mut deltas = one_call("{}");
        deltas.push(finish_delta("tool_calls"));
        assert!(assemble(deltas).is_ok());
    }

    #[test]
    fn fragments_after_the_finish_reason_are_refused() {
        let mut deltas = one_call("{}");
        deltas.push(calls_delta(vec![frag(0, None, None, Some(" "))]));
        assert_eq!(error_of(deltas), ToolCallError::FragmentAfterFinish);
    }

    #[test]
    fn calls_only_count_with_the_tool_calls_finish_reason() {
        let fragments = calls_delta(vec![frag(0, Some("c"), Some("read"), Some("{}"))]);
        assert_eq!(
            error_of(vec![fragments.clone(), finish_delta("stop")]),
            ToolCallError::UnexpectedFinish
        );
        assert_eq!(
            error_of(vec![fragments.clone(), finish_delta("content_filter")]),
            ToolCallError::UnexpectedFinish
        );
        assert_eq!(
            error_of(vec![fragments, finish_delta("length")]),
            ToolCallError::Truncated
        );
    }

    #[test]
    fn a_cut_off_call_with_length_is_truncated_not_executable() {
        let deltas = vec![
            calls_delta(vec![frag(
                0,
                Some("c"),
                Some("write"),
                Some("{\"path\":\"a"),
            )]),
            finish_delta("length"),
        ];
        assert_eq!(error_of(deltas), ToolCallError::Truncated);
    }

    #[test]
    fn tool_calls_finish_without_calls_is_an_error() {
        assert_eq!(
            error_of(vec![finish_delta("tool_calls")]),
            ToolCallError::NoCalls
        );
    }

    #[test]
    fn plain_answers_end_without_calls() {
        for (reason, kind) in [
            ("stop", FinishKind::Stop),
            ("length", FinishKind::Length),
            ("content_filter", FinishKind::ContentFilter),
        ] {
            let turn = assemble(vec![finish_delta(reason)]).unwrap();
            assert!(turn.calls.is_empty());
            assert_eq!(turn.finish, kind);
        }
    }

    #[test]
    fn an_unfinished_stream_never_yields_calls() {
        let mut assembler = ToolCallAssembler::new();
        for delta in one_call("{}") {
            assembler.push(&delta).unwrap();
        }
        assert_eq!(assembler.finish_with(false), Err(ToolCallError::Incomplete));
    }

    #[test]
    fn an_error_is_sticky_and_hands_out_nothing() {
        let mut assembler = ToolCallAssembler::new();
        let bad = calls_delta(vec![frag(0, Some("a bad id"), Some("read"), Some("{}"))]);
        assert_eq!(assembler.push(&bad), Err(ToolCallError::InvalidId));

        let good = calls_delta(vec![frag(0, Some("c"), Some("read"), Some("{}"))]);
        assert_eq!(assembler.push(&good), Err(ToolCallError::InvalidId));
        assert_eq!(
            assembler.push(&finish_delta("tool_calls")),
            Err(ToolCallError::InvalidId)
        );
        assert_eq!(assembler.finish_with(true), Err(ToolCallError::InvalidId));
    }

    #[test]
    fn a_completed_call_converts_to_a_history_entry() {
        let turn = assemble(one_call("{\"path\":\"a.txt\"}")).unwrap();
        let call = turn.calls.into_iter().next().unwrap().into_chat_tool_call();
        assert_eq!(call.id, "call_1");
        assert_eq!(call.name, "read");
        assert_eq!(call.arguments, "{\"path\":\"a.txt\"}");
    }

    #[test]
    fn debug_and_error_output_never_contain_model_data() {
        const SECRET: &str = "TOP-SECRET-MODEL-DATA";
        let id = format!("id-{SECRET}");
        let name = format!("name-{SECRET}");
        let args = format!("{{\"k\":\"{SECRET}\"}}");

        let mut assembler = ToolCallAssembler::new();
        let delta = calls_delta(vec![frag(0, Some(&id), Some(&name), Some(&args))]);
        assembler.push(&delta).unwrap();
        assert!(!format!("{assembler:?}").contains(SECRET));

        let turn = assembler.finish_with(false);
        assert!(!format!("{turn:?}").contains(SECRET));

        let mut deltas = vec![delta.clone()];
        deltas.push(finish_delta("tool_calls"));
        let turn = assemble(deltas).unwrap();
        assert!(!format!("{turn:?}").contains(SECRET));
        assert!(!format!("{:?}", turn.calls[0]).contains(SECRET));

        let conflicting = vec![
            delta,
            calls_delta(vec![frag(0, Some(&format!("other-{SECRET}")), None, None)]),
        ];
        let error = assemble(conflicting).unwrap_err();
        for text in [
            format!("{error:?}"),
            error.to_string(),
            error.user_message().to_owned(),
        ] {
            assert!(!text.contains(SECRET));
        }
    }

    // ---- through a real ChatStream -------------------------------------

    const BASE: &str = "https://evren.test/v1";

    fn client(steps: Vec<Step>) -> EvrenClient {
        let transport = Arc::new(ScriptedTransport::new(200, steps));
        let key = ApiKey::new("evren_llm_test-secret_123").expect("valid test key");
        EvrenClient::for_test(transport, BASE, key)
    }

    fn request() -> ChatRequest {
        ChatRequest::new("model-a", vec![ChatMessage::user("Merhaba")])
    }

    fn sse(data: &str) -> Vec<u8> {
        format!("data: {data}\n\n").into_bytes()
    }

    fn tool_chunk(calls: serde_json::Value) -> Vec<u8> {
        sse(
            &json!({ "choices": [{ "delta": { "tool_calls": calls }, "finish_reason": null }] })
                .to_string(),
        )
    }

    fn finish_chunk(reason: &str) -> Vec<u8> {
        sse(&json!({ "choices": [{ "delta": {}, "finish_reason": reason }] }).to_string())
    }

    fn full_stream() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(sse(
            &json!({ "choices": [{ "delta": { "role": "assistant", "content": "" } }] })
                .to_string(),
        ));
        bytes.extend(tool_chunk(json!([
            { "index": 0, "id": "call_1", "type": "function",
              "function": { "name": "read", "arguments": "" } }
        ])));
        bytes.extend(b": keep-alive\n\n".to_vec());
        bytes.extend(tool_chunk(json!([
            { "index": 0, "function": { "arguments": "{\"pa" } },
            { "index": 1, "id": "call_2", "function": { "name": "list", "arguments": "{}" } }
        ])));
        bytes.extend(tool_chunk(json!([
            { "index": 0, "function": { "arguments": "th\":\"ç.txt\"}" } }
        ])));
        bytes.extend(finish_chunk("tool_calls"));
        bytes.extend(sse("[DONE]"));
        bytes
    }

    #[tokio::test]
    async fn collects_a_whole_turn_from_a_stream() {
        let client = client(vec![Step::Chunk(full_stream())]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let turn = collect_turn(&mut stream).await.expect("complete turn");

        assert!(stream.is_done());
        assert_eq!(turn.finish, FinishKind::ToolCalls);
        let seen: Vec<_> = turn
            .calls
            .iter()
            .map(|call| (call.id(), call.name(), call.arguments().clone()))
            .collect();
        assert_eq!(
            seen,
            [
                ("call_1", "read", json!({ "path": "ç.txt" })),
                ("call_2", "list", json!({})),
            ]
        );
    }

    #[tokio::test]
    async fn the_result_does_not_depend_on_where_the_network_splits_bytes() {
        let whole = full_stream();
        let expected = {
            let client = client(vec![Step::Chunk(whole.clone())]);
            let mut stream = client.chat_stream(&request()).await.unwrap();
            collect_turn(&mut stream).await.unwrap()
        };

        for split in 0..=whole.len() {
            let (head, tail) = whole.split_at(split);
            let client = client(vec![Step::Chunk(head.to_vec()), Step::Chunk(tail.to_vec())]);
            let mut stream = client.chat_stream(&request()).await.unwrap();
            let turn = collect_turn(&mut stream).await.unwrap_or_else(|error| {
                panic!("split at {split} failed: {error}");
            });
            assert_eq!(turn, expected, "split at {split}");
        }
    }

    fn without_done() -> Vec<u8> {
        // Everything is complete except the [DONE] sentinel.
        let mut bytes = full_stream();
        let done = sse("[DONE]");
        bytes.truncate(bytes.len() - done.len());
        bytes
    }

    #[tokio::test]
    async fn a_dropped_connection_before_done_returns_no_calls() {
        let client = client(vec![Step::Chunk(without_done()), Step::Fail]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(
            collect_turn(&mut stream).await,
            Err(ToolCallError::Stream(ChatError::Interrupted))
        );
        assert!(!stream.is_done());
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_stream_before_done_returns_no_calls() {
        let client = client(vec![Step::Chunk(without_done()), Step::Hang]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(
            collect_turn(&mut stream).await,
            Err(ToolCallError::Stream(ChatError::TimedOut))
        );
        assert!(!stream.is_done());
    }

    #[tokio::test]
    async fn a_clean_close_without_done_is_not_a_finished_turn() {
        let client = client(vec![Step::Chunk(without_done())]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(
            collect_turn(&mut stream).await,
            Err(ToolCallError::Stream(ChatError::Interrupted))
        );
    }

    #[tokio::test]
    async fn done_without_a_finish_reason_returns_no_calls() {
        let mut bytes = Vec::new();
        bytes.extend(tool_chunk(json!([
            { "index": 0, "id": "c", "function": { "name": "read", "arguments": "{}" } }
        ])));
        bytes.extend(sse("[DONE]"));
        let client = client(vec![Step::Chunk(bytes)]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(
            collect_turn(&mut stream).await,
            Err(ToolCallError::MissingFinishReason)
        );
    }

    #[tokio::test]
    async fn a_fragment_without_an_index_is_a_malformed_stream() {
        let mut bytes = Vec::new();
        bytes.extend(tool_chunk(json!([
            { "id": "c", "function": { "name": "read", "arguments": "{}" } }
        ])));
        bytes.extend(finish_chunk("tool_calls"));
        bytes.extend(sse("[DONE]"));
        let client = client(vec![Step::Chunk(bytes)]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(
            collect_turn(&mut stream).await,
            Err(ToolCallError::Stream(ChatError::Malformed))
        );
    }

    #[tokio::test]
    async fn two_unindexed_fragments_are_not_glued_by_position() {
        // Both would have landed on position 0 in different chunks.
        let mut bytes = Vec::new();
        bytes.extend(tool_chunk(json!([
            { "index": 1, "id": "b", "function": { "name": "list", "arguments": "{" } }
        ])));
        bytes.extend(tool_chunk(json!([
            { "function": { "arguments": "}" } }
        ])));
        bytes.extend(finish_chunk("tool_calls"));
        bytes.extend(sse("[DONE]"));
        let client = client(vec![Step::Chunk(bytes)]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(
            collect_turn(&mut stream).await,
            Err(ToolCallError::Stream(ChatError::Malformed))
        );
    }

    #[tokio::test]
    async fn finishing_with_a_stream_that_is_not_done_is_incomplete() {
        let client = client(vec![Step::Chunk(tool_chunk(json!([
            { "index": 0, "id": "c", "function": { "name": "read", "arguments": "{}" } }
        ])))]);
        let mut stream = client.chat_stream(&request()).await.unwrap();

        let mut assembler = ToolCallAssembler::new();
        let delta = stream.next_delta().await.unwrap().unwrap();
        assembler.push(&delta).unwrap();
        assembler.push(&finish_delta("tool_calls")).unwrap();
        assert_eq!(assembler.finish(&stream), Err(ToolCallError::Incomplete));
    }

    #[tokio::test]
    async fn a_plain_text_answer_collects_as_a_turn_without_calls() {
        let mut bytes = sse(
            &json!({ "choices": [{ "delta": { "content": "Merhaba" }, "finish_reason": null }] })
                .to_string(),
        );
        bytes.extend(finish_chunk("stop"));
        bytes.extend(sse("[DONE]"));
        let client = client(vec![Step::Chunk(bytes)]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let turn = collect_turn(&mut stream).await.unwrap();
        assert!(turn.calls.is_empty());
        assert_eq!(turn.finish, FinishKind::Stop);
    }
}
