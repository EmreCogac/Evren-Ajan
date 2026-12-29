//! The agent loop: message → model → tool call → approval → run → result → model.

use std::{future::Future, time::Duration};

use evren_policy::approval::Approver;
use serde_json::Value;
use thiserror::Error;

use crate::{
    context::{ContextTooLarge, DEFAULT_CONTEXT_BYTES, fit},
    history::HistoryError,
    message::{Message, ToolCall},
    output::{OutputLimits, limit_output},
    prompt::system_prompt,
    registry::ToolRegistry,
    tool::ToolError,
};

/// Most model answers for one user message.
pub const DEFAULT_MAX_TURNS: usize = 25;
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// A last bound on every tool result, whatever the tool did itself.
pub(crate) const RESULT_LIMITS: OutputLimits = OutputLimits {
    max_lines: 1500,
    max_bytes: 60_000,
};
const INTERRUPTED: &str =
    "İşlem kesildi; bu araç çağrısının sonucu bilinmiyor ve kendiliğinden tekrarlanmaz.";
const NOT_RUN: &str = "İşlem sınırına ulaşıldığı için bu araç çalıştırılmadı.";

/// A piece of the answer while it is still arriving.
#[derive(Clone, Copy)]
pub enum Delta<'a> {
    Text(&'a str),
    Reasoning(&'a str),
}

/// One finished model answer.
#[derive(Clone, Default)]
pub struct ModelTurn {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    /// The answer stopped before it was complete.
    pub cut_off: bool,
}

/// A failed model request, already worded for the user.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct ModelError(pub &'static str);

/// The model behind the agent. The system message is the first entry of
/// `messages`, and `tools_json` is the same bytes in every call.
pub trait ChatModel: Send + Sync {
    fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> impl Future<Output = Result<ModelTurn, ModelError>> + Send + 'a;

    /// Why a call from the latest answer must not run, told to the model.
    fn refusal(&self, _call: &ToolCall) -> Option<&'static str> {
        None
    }
}

/// What the interface can show while the agent works.
pub enum AgentEvent<'a> {
    Text(&'a str),
    Reasoning(&'a str),
    ToolStarted {
        name: &'a str,
        target: &'a str,
        arguments: &'a Value,
    },
    ToolFinished {
        name: &'a str,
        result: Result<(), ToolError>,
    },
    /// The answer was cut off by a length limit.
    CutOff,
    /// The conversation grew. Save it now to be able to resume after a crash;
    /// the system message is not included.
    History(&'a [Message]),
    /// The conversation is being saved and this save failed.
    SaveFailed(HistoryError),
}

pub trait Observer: Send {
    fn on_event(&mut self, event: AgentEvent<'_>);
}

impl<F: FnMut(AgentEvent<'_>) + Send> Observer for F {
    fn on_event(&mut self, event: AgentEvent<'_>) {
        self(event)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AgentError {
    #[error(transparent)]
    Model(#[from] ModelError),
    #[error(transparent)]
    Context(#[from] ContextTooLarge),
    #[error("İş çok uzadığı için durduruldu. İstersen \"devam et\" yazabilirsin.")]
    TurnLimit,
}

pub struct Agent<M, A> {
    model: M,
    approver: A,
    registry: ToolRegistry,
    tools_json: Vec<u8>,
    messages: Vec<Message>,
    max_turns: usize,
    context_bytes: usize,
}

impl<M: ChatModel, A: Approver + Sync> Agent<M, A> {
    pub fn new(model: M, approver: A, registry: ToolRegistry) -> Self {
        let tools_json = registry.definitions_json();
        Self {
            model,
            approver,
            registry,
            tools_json,
            messages: vec![Message::system(system_prompt())],
            max_turns: DEFAULT_MAX_TURNS,
            context_bytes: DEFAULT_CONTEXT_BYTES,
        }
    }

    pub fn with_max_turns(mut self, max_turns: usize) -> Self {
        self.max_turns = max_turns.max(1);
        self
    }

    pub fn with_context_bytes(mut self, context_bytes: usize) -> Self {
        self.context_bytes = context_bytes;
        self
    }

    pub fn model(&self) -> &M {
        &self.model
    }

    pub(crate) fn model_mut(&mut self) -> &mut M {
        &mut self.model
    }

    /// Adds or takes away tools, only between runs. The definitions sent to
    /// the model change with them.
    pub(crate) fn change_tools<T>(&mut self, change: impl FnOnce(&mut ToolRegistry) -> T) -> T {
        let result = change(&mut self.registry);
        self.tools_json = self.registry.definitions_json();
        result
    }

    pub(crate) fn registry(&self) -> &ToolRegistry {
        &self.registry
    }

    /// The conversation without the system message and the session context.
    pub fn history(&self) -> &[Message] {
        &self.messages[self.history_start()..]
    }

    fn history_start(&self) -> usize {
        1 + usize::from(matches!(
            self.messages.get(1),
            Some(Message::Context { .. })
        ))
    }

    /// Sets what is sent after the system message as background for this
    /// session, see [`crate::memory::context`]. Set it once when a session
    /// starts, also for a loaded one; `None` removes it.
    pub fn set_session_context(&mut self, context: Option<String>) {
        self.messages.drain(1..self.history_start());
        if let Some(content) = context {
            self.messages.insert(1, Message::Context { content });
        }
    }

    /// Gives every tool call without a result one that says it was
    /// interrupted. Stopping a run drops its future, which can leave such
    /// calls behind; they are never run again on their own.
    pub fn close_interrupted_calls(&mut self) {
        let mut index = 0;
        while index < self.messages.len() {
            let Message::Assistant { tool_calls, .. } = &self.messages[index] else {
                index += 1;
                continue;
            };
            let mut missing: Vec<String> = tool_calls.iter().map(|call| call.id.clone()).collect();
            let mut end = index + 1;
            while let Some(Message::Tool { tool_call_id, .. }) = self.messages.get(end) {
                missing.retain(|id| id != tool_call_id);
                end += 1;
            }
            let added = missing.len();
            self.messages.splice(
                end..end,
                missing
                    .into_iter()
                    .map(|id| Message::tool_result(id, INTERRUPTED)),
            );
            index = end + added;
        }
    }

    /// Continues an earlier conversation. System and context messages in
    /// `history` are dropped: the current ones are the only ones.
    pub fn restore(&mut self, history: Vec<Message>) {
        self.messages.truncate(self.history_start());
        self.messages.extend(history.into_iter().filter(|message| {
            !matches!(message, Message::System { .. } | Message::Context { .. })
        }));
        self.close_interrupted_calls();
    }

    /// Answers one user message, running the tools the model asks for.
    ///
    /// Every tool call gets a result in the history, also when it was refused
    /// or failed, so the conversation stays valid for the next request.
    pub async fn run(
        &mut self,
        input: &str,
        observer: &mut impl Observer,
    ) -> Result<(), AgentError> {
        // A stopped earlier run may have left calls open.
        self.close_interrupted_calls();
        self.messages.push(Message::user(input));
        observer.on_event(AgentEvent::History(self.history()));
        for turn in 1..=self.max_turns {
            let request = fit(&self.messages, self.tools_json.len(), self.context_bytes)?;
            let answer = self
                .model
                .complete(&request, &self.tools_json, &mut |delta| {
                    observer.on_event(match delta {
                        Delta::Text(text) => AgentEvent::Text(text),
                        Delta::Reasoning(text) => AgentEvent::Reasoning(text),
                    });
                })
                .await?;

            if answer.cut_off {
                observer.on_event(AgentEvent::CutOff);
            }
            if answer.tool_calls.is_empty() {
                self.messages.push(Message::assistant(answer.text));
                observer.on_event(AgentEvent::History(self.history()));
                return Ok(());
            }
            self.messages.push(Message::Assistant {
                content: (!answer.text.is_empty()).then(|| answer.text.clone()),
                tool_calls: answer.tool_calls.clone(),
            });
            // Saved before anything runs, so a crash leaves a trace of it.
            observer.on_event(AgentEvent::History(self.history()));
            for call in &answer.tool_calls {
                let content = if turn == self.max_turns {
                    self.registry.record_refused(&call.name);
                    NOT_RUN.to_owned()
                } else {
                    self.run_tool(call, observer).await
                };
                self.messages
                    .push(Message::tool_result(call.id.clone(), content));
                observer.on_event(AgentEvent::History(self.history()));
            }
        }
        Err(AgentError::TurnLimit)
    }

    /// Runs one call and returns what the model is told about it.
    async fn run_tool(&self, call: &ToolCall, observer: &mut impl Observer) -> String {
        let name = call.name.as_str();
        if let Some(reason) = self.model.refusal(call) {
            self.registry.record_refused(name);
            return format!("Hata: {reason}");
        }
        let prepared = self.registry.get(name).and_then(|tool| {
            let arguments = tool.restore(&call.arguments);
            Ok((tool.target(&arguments)?, arguments))
        });
        let (target, arguments) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.registry.record_refused(name);
                return format!("Hata: {error}");
            }
        };
        observer.on_event(AgentEvent::ToolStarted {
            name,
            target: &target,
            arguments: &arguments,
        });
        let result = self
            .registry
            .execute(name, &arguments, &target, &self.approver, APPROVAL_TIMEOUT)
            .await;
        observer.on_event(AgentEvent::ToolFinished {
            name,
            result: match &result {
                // A tool that explains its failure to the model still failed.
                Ok(output) if output.is_failure() => Err(ToolError::ExecutionFailed),
                Ok(_) => Ok(()),
                Err(error) => Err(*error),
            },
        });
        match result {
            Ok(output) => limit_output(output.content(), RESULT_LIMITS).text,
            Err(error) => format!("Hata: {error}"),
        }
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::{collections::VecDeque, sync::Mutex};

    use evren_policy::approval::{ApprovalRequest, ApprovalUnavailable, UserDecision};
    use serde_json::Value;

    use super::*;

    /// Answers with prepared turns and remembers what it was sent.
    #[derive(Default)]
    pub(crate) struct FakeModel {
        pub(crate) turns: Mutex<VecDeque<ModelTurn>>,
        pub(crate) seen: Mutex<Vec<(Vec<Message>, Vec<u8>)>>,
    }

    impl FakeModel {
        pub(crate) fn new(turns: impl IntoIterator<Item = ModelTurn>) -> Self {
            Self {
                turns: Mutex::new(turns.into_iter().collect()),
                seen: Mutex::default(),
            }
        }
    }

    impl ChatModel for FakeModel {
        async fn complete<'a>(
            &'a self,
            messages: &'a [Message],
            tools_json: &'a [u8],
            on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
        ) -> Result<ModelTurn, ModelError> {
            self.seen
                .lock()
                .unwrap()
                .push((messages.to_vec(), tools_json.to_vec()));
            let turn = self
                .turns
                .lock()
                .unwrap()
                .pop_front()
                .ok_or(ModelError("model yanıtı kalmadı"))?;
            on_delta(Delta::Text(&turn.text));
            Ok(turn)
        }
    }

    pub(crate) struct Always(pub(crate) UserDecision);

    impl Approver for Always {
        async fn request_approval(
            &self,
            _request: ApprovalRequest<'_>,
        ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
            Ok(Some(self.0))
        }
    }

    pub(crate) fn says(text: &str) -> ModelTurn {
        ModelTurn {
            text: text.to_owned(),
            ..ModelTurn::default()
        }
    }

    pub(crate) fn calls(name: &str, arguments: Value) -> ModelTurn {
        ModelTurn {
            tool_calls: vec![ToolCall {
                id: format!("call-{name}"),
                name: name.to_owned(),
                arguments,
            }],
            ..ModelTurn::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use evren_policy::approval::UserDecision;
    use serde_json::json;

    use super::testing::*;
    use super::*;
    use crate::tools::{
        read::ReadFile,
        testing::Sandbox,
        write::{EditFile, WriteContext},
    };

    fn agent(
        sandbox: &Sandbox,
        decision: UserDecision,
        turns: Vec<ModelTurn>,
    ) -> Agent<FakeModel, Always> {
        let mut registry = ToolRegistry::new();
        registry
            .register(Box::new(ReadFile(sandbox.context.clone())))
            .unwrap();
        registry
            .register(Box::new(EditFile(WriteContext::new(
                sandbox.context.clone(),
            ))))
            .unwrap();
        Agent::new(FakeModel::new(turns), Always(decision), registry)
    }

    fn results(agent: &Agent<FakeModel, Always>) -> Vec<String> {
        agent
            .history()
            .iter()
            .filter_map(|message| match message {
                Message::Tool { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect()
    }

    fn read_then_edit() -> Vec<ModelTurn> {
        vec![
            calls("read_file", json!({"path": "not.txt"})),
            calls(
                "edit_file",
                json!({"path": "not.txt", "old_text": "70", "new_text": "85"}),
            ),
            says("Notu güncelledim."),
        ]
    }

    #[tokio::test]
    async fn reads_and_edits_a_file_end_to_end() {
        let sandbox = Sandbox::new();
        sandbox.write("not.txt", b"Ali: 70\n");
        let mut agent = agent(&sandbox, UserDecision::Approved, read_then_edit());
        let mut shown = Vec::new();
        agent
            .run("notu 85 yap", &mut |event: AgentEvent<'_>| {
                if let AgentEvent::ToolStarted { name, target, .. } = event {
                    shown.push(format!("{name} {target}"));
                }
            })
            .await
            .unwrap();

        assert_eq!(fs::read(sandbox.path("not.txt")).unwrap(), b"Ali: 85\n");
        assert_eq!(shown, ["read_file not.txt", "edit_file not.txt"]);
        assert_eq!(results(&agent), ["Ali: 70\n", "Dosya güncellendi."]);
    }

    #[tokio::test]
    async fn a_refused_tool_does_not_run_and_the_model_is_told() {
        let sandbox = Sandbox::new();
        sandbox.write("not.txt", b"Ali: 70\n");
        let mut agent = agent(&sandbox, UserDecision::Denied, read_then_edit());
        agent
            .run("notu 85 yap", &mut |_: AgentEvent<'_>| {})
            .await
            .unwrap();

        assert_eq!(fs::read(sandbox.path("not.txt")).unwrap(), b"Ali: 70\n");
        assert_eq!(results(&agent)[1], "Hata: İşlem için onay verilmedi.");
    }

    #[tokio::test]
    async fn prompt_and_tool_definitions_are_identical_in_every_request() {
        let sandbox = Sandbox::new();
        sandbox.write("not.txt", b"Ali: 70\n");
        let mut agent = agent(&sandbox, UserDecision::Approved, read_then_edit());
        agent
            .run("notu 85 yap", &mut |_: AgentEvent<'_>| {})
            .await
            .unwrap();

        let seen = agent.model().seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        for (messages, tools) in seen.iter() {
            assert!(messages[0] == Message::system(system_prompt()));
            assert_eq!(tools, &seen[0].1);
        }
        // Earlier entries never change.
        assert!(seen[2].0.starts_with(&seen[1].0));
    }

    #[tokio::test]
    async fn a_long_conversation_is_trimmed_in_the_request_but_not_in_the_history() {
        let sandbox = Sandbox::new();
        sandbox.write("not.txt", "a".repeat(6000).as_bytes());
        let turns = vec![
            calls("read_file", json!({"path": "not.txt"})),
            says("bir"),
            says("iki"),
        ];
        let mut agent = agent(&sandbox, UserDecision::Approved, turns);
        let fixed = agent.tools_json.len();
        agent = agent.with_context_bytes(fixed + system_prompt().len() + 4000 + 6000);
        let mut quiet = |_: AgentEvent<'_>| {};
        agent.run("oku", &mut quiet).await.unwrap();
        agent.run(&"b".repeat(5000), &mut quiet).await.unwrap();

        let seen = agent.model().seen.lock().unwrap();
        let sent = &seen[2].0;
        assert!(sent[0] == Message::system(system_prompt()));
        assert!(sent.iter().all(|message| !matches!(
            message,
            Message::Tool { content, .. } if content.len() >= 6000
        )));
        assert_eq!(results(&agent)[0].len(), 6000);
    }

    #[tokio::test]
    async fn a_stopped_call_is_marked_and_never_run_again() {
        struct Never;
        impl Approver for Never {
            async fn request_approval(
                &self,
                _request: evren_policy::approval::ApprovalRequest<'_>,
            ) -> Result<Option<UserDecision>, evren_policy::approval::ApprovalUnavailable>
            {
                std::future::pending().await
            }
        }

        let sandbox = Sandbox::new();
        sandbox.write("not.txt", b"70");
        let mut registry = ToolRegistry::new();
        registry
            .register(Box::new(EditFile(WriteContext::new(
                sandbox.context.clone(),
            ))))
            .unwrap();
        let edit = json!({"path": "not.txt", "old_text": "70", "new_text": "85"});
        let model = FakeModel::new(vec![calls("edit_file", edit), says("Tamam.")]);
        let mut agent = Agent::new(model, Never, registry);
        let mut saved = Vec::new();
        let mut observer = |event: AgentEvent<'_>| {
            if let AgentEvent::History(history) = event {
                saved = history.to_vec();
            }
        };

        // The user stops while the approval question is open.
        let stopped = tokio::time::timeout(
            Duration::from_millis(50),
            agent.run("notu 85 yap", &mut observer),
        )
        .await;
        assert!(stopped.is_err());
        assert_eq!(saved.len(), 2);

        // Reopening the saved conversation closes the call without running it.
        agent.restore(saved);
        agent
            .run("ne oldu?", &mut |_: AgentEvent<'_>| {})
            .await
            .unwrap();
        assert_eq!(fs::read(sandbox.path("not.txt")).unwrap(), b"70");
        assert!(agent.history()[2] == Message::tool_result("call-edit_file", INTERRUPTED));
    }

    #[tokio::test]
    async fn unknown_tools_and_endless_calls_are_bounded() {
        let sandbox = Sandbox::new();
        let turns = vec![calls("format_disk", json!({})); 3];
        let mut agent = agent(&sandbox, UserDecision::Approved, turns).with_max_turns(3);
        let result = agent.run("x", &mut |_: AgentEvent<'_>| {}).await;
        assert_eq!(result, Err(AgentError::TurnLimit));
        let results = results(&agent);
        assert_eq!(results.len(), 3);
        assert_eq!(results[0], "Hata: İstenen araç bulunamadı.");
        assert_eq!(results[2], NOT_RUN);
        // The call that was not run is on record too.
        assert_eq!(sandbox.audit_text().matches("\"refused\"").count(), 3);
    }
}
