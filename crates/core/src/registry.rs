//! Registry of the tools offered to the model.

use std::{collections::BTreeMap, time::Duration};

use evren_policy::{
    approval::{ApprovalDenied, ApprovalLevel, ApprovalRequest, Approver, check_approval},
    audit::{AuditLog, Outcome},
};
use serde_json::{Value, json};
use thiserror::Error;

use crate::{
    canonical::canonical_json,
    message::ToolOutput,
    paths::PathError,
    skills,
    text::{is_hidden, spelled},
    tool::{Rejection, Tool, ToolError},
    tools::{AUDIT_FAILED, REFUSED_TARGET},
};

const MAX_NAME_BYTES: usize = 64;
const MAX_DESCRIPTION_BYTES: usize = 2048;
pub(crate) const MAX_TARGET_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RegistryError {
    #[error("Araç adı geçersiz.")]
    InvalidName,
    #[error("Bu adla bir araç zaten kayıtlı: {0}")]
    DuplicateName(String),
    #[error("Araç açıklaması geçersiz.")]
    InvalidDescription,
    #[error("Araç parametre şeması geçersiz.")]
    InvalidParameters,
}

/// Names are ASCII `[a-z][a-z0-9_]*`, at most 64 bytes.
pub fn is_valid_tool_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= MAX_NAME_BYTES
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A tool together with the metadata captured when it was registered.
pub struct RegisteredTool {
    tool: Box<dyn Tool>,
    name: String,
    approval_level: ApprovalLevel,
    definition: Vec<u8>,
}

impl RegisteredTool {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The arguments to show and run, see [`Tool::restore`].
    pub fn restore(&self, arguments: &Value) -> Value {
        self.tool.restore(arguments)
    }

    /// What a call with these arguments would act on.
    pub fn target(&self, arguments: &Value) -> Result<String, ToolError> {
        self.tool.target(arguments)
    }

    /// The level fixed at registration. It does not depend on call arguments.
    pub fn approval_level(&self) -> ApprovalLevel {
        self.approval_level
    }

    /// Canonical JSON of this tool's definition for the model request.
    pub fn definition_json(&self) -> &[u8] {
        &self.definition
    }
}

/// Make a caller-supplied target safe to show in an approval prompt, so that
/// different names read differently: hidden and bidirectional characters, line
/// breaks, tabs, unusual spaces and repeated, leading or trailing spaces are
/// spelled out as `<U+202E>`, and the text is cut to `MAX_TARGET_CHARS` in the
/// middle, so that the file name at the end stays. `None` if nothing visible
/// remains.
fn clean_target(target: &str) -> Option<String> {
    // Each piece is one character as it will be shown, never cut apart.
    let mut pieces: Vec<String> = Vec::new();
    let mut visible = false;
    let mut previous = None;
    let mut rest = target.chars();
    while let Some(c) = rest.next() {
        let next = rest.clone().next();
        let lone_space =
            c == ' ' && previous.is_some_and(|p| p != ' ') && next.is_some_and(|n| n != ' ');
        // Text that looks like a spelled out character must not pass for one.
        let imitation = c == '<' && rest.as_str().starts_with("U+");
        visible |= !c.is_whitespace() && !is_hidden(c);
        pieces.push(
            if imitation || is_hidden(c) || (c.is_whitespace() && !lone_space) {
                spelled(c)
            } else {
                c.to_string()
            },
        );
        previous = Some(c);
    }
    if !visible {
        return None;
    }
    if pieces.iter().map(|p| p.chars().count()).sum::<usize>() <= MAX_TARGET_CHARS {
        return Some(pieces.concat());
    }
    let fitting = |pieces: &mut dyn Iterator<Item = &String>, mut room: usize| {
        pieces
            .take_while(|piece| {
                let length = piece.chars().count();
                let fits = length <= room;
                room = if fits { room - length } else { 0 };
                fits
            })
            .count()
    };
    let head = fitting(&mut pieces.iter(), MAX_TARGET_CHARS / 2);
    let tail = fitting(&mut pieces.iter().rev(), MAX_TARGET_CHARS / 2);
    Some(format!(
        "{}…{}",
        pieces[..head].concat(),
        pieces[pieces.len() - tail..].concat()
    ))
}

/// Hidden and bidirectional characters are spelled out; line breaks stay.
fn visible_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c != '\n' && is_hidden(c) {
            out.push_str(&spelled(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// Records how a call ended. A call dropped while it waits or runs (the user
/// stopped it) is recorded as unanswered.
struct Trail<'a> {
    log: Option<&'a AuditLog>,
    tool: &'a str,
    target: &'a str,
}

impl<'a> Trail<'a> {
    fn start(log: Option<&'a AuditLog>, tool: &'a str, target: &'a str) -> Result<Self, ToolError> {
        if let Some(log) = log {
            log.record(tool, target, Outcome::Requested)
                .map_err(|_| ToolError::Refused(AUDIT_FAILED))?;
        }
        Ok(Self { log, tool, target })
    }

    fn end(mut self, outcome: Outcome) {
        self.write(outcome);
    }

    fn write(&mut self, outcome: Outcome) {
        // The action is already decided; a failure here cannot undo it, and
        // the request record is in place.
        if let Some(log) = self.log.take() {
            let _ = log.record(self.tool, self.target, outcome);
        }
    }
}

impl Drop for Trail<'_> {
    fn drop(&mut self) {
        self.write(Outcome::Unanswered);
    }
}

fn outcome_of(result: &Result<ToolOutput, ToolError>) -> Outcome {
    match result {
        Ok(output) if output.is_failure() => Outcome::Failed,
        Ok(_) => Outcome::Done,
        Err(ToolError::NotApproved(ApprovalDenied::Rejected)) => Outcome::Denied,
        Err(ToolError::NotApproved(_)) => Outcome::Unanswered,
        Err(
            ToolError::ExecutionFailed
            | ToolError::Failed(_)
            | ToolError::Path(PathError::Io(_) | PathError::Damaged),
        ) => Outcome::Failed,
        Err(_) => Outcome::Refused,
    }
}

/// Tools keyed by name. Registration order has no effect on lookups or on the
/// serialized definitions.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, RegisteredTool>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: Box<dyn Tool>) -> Result<(), RegistryError> {
        let name = tool.name().to_owned();
        if !is_valid_tool_name(&name) {
            return Err(RegistryError::InvalidName);
        }
        if self.tools.contains_key(&name) {
            return Err(RegistryError::DuplicateName(name));
        }

        let description = tool.description();
        // The skill tool carries the list of skills in its description.
        let limit = if name == skills::TOOL_NAME {
            skills::MAX_CATALOGUE_BYTES
        } else {
            MAX_DESCRIPTION_BYTES
        };
        if description.trim().is_empty() || description.len() > limit {
            return Err(RegistryError::InvalidDescription);
        }

        let parameters = tool.parameters();
        if parameters.get("type").and_then(Value::as_str) != Some("object") {
            return Err(RegistryError::InvalidParameters);
        }

        let definition = canonical_json(&json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": parameters,
            },
        }))
        .map_err(|_| RegistryError::InvalidParameters)?;

        let approval_level = tool.approval_level();
        self.tools.insert(
            name.clone(),
            RegisteredTool {
                tool,
                name,
                approval_level,
                definition,
            },
        );
        Ok(())
    }

    pub fn get(&self, name: &str) -> Result<&RegisteredTool, ToolError> {
        self.tools.get(name).ok_or(ToolError::UnknownTool)
    }

    /// The only way to run a registered tool. The approval check runs here,
    /// with the level and name fixed at registration, so a caller cannot skip
    /// it or pick a weaker level. The tool is not called unless the check
    /// passes; the approval covers this one call only.
    ///
    /// `target` is the display-safe object of the action (for example a file
    /// path) shown to the user. It must not contain secrets. It is cleaned
    /// and shortened before display; a target with nothing visible is
    /// refused as `InvalidArguments`.
    ///
    /// Follows `check_approval`: levels above `Read` need a Tokio runtime
    /// with time enabled.
    pub async fn execute(
        &self,
        name: &str,
        arguments: &Value,
        target: &str,
        approver: &impl Approver,
        response_timeout: Duration,
    ) -> Result<ToolOutput, ToolError> {
        let registered = self.get(name).inspect_err(|_| self.record_refused(name))?;
        let Some(shown) = clean_target(target) else {
            self.record_refused(name);
            return Err(ToolError::InvalidArguments);
        };
        let trail = Trail::start(registered.tool.audit_log(), &registered.name, target)?;

        let details = if registered.approval_level == ApprovalLevel::Read {
            Ok(None)
        } else {
            registered.tool.approval_details(arguments)
        };
        let result = match details {
            Err(Rejection::Tool(error)) => Err(error),
            Err(Rejection::Explain(why)) => Ok(ToolOutput::failure(format!("Hata: {why}"))),
            Ok(details) => {
                let details = details.as_deref().map(visible_lines);
                let approved = check_approval(
                    ApprovalRequest {
                        level: registered.approval_level,
                        tool: &registered.name,
                        target: &shown,
                        details: details.as_deref(),
                    },
                    approver,
                    response_timeout,
                )
                .await;
                match approved {
                    Ok(()) => registered.tool.execute(arguments).await,
                    Err(denied) => Err(denied.into()),
                }
            }
        };
        trail.end(outcome_of(&result));
        result
    }

    /// Records a call that was turned down before it could be asked about.
    /// Nothing the model made up reaches the log.
    pub fn record_refused(&self, name: &str) {
        let (log, name) = match self.tools.get(name) {
            Some(registered) => (registered.tool.audit_log(), registered.name.as_str()),
            None => (
                self.tools.values().find_map(|t| t.tool.audit_log()),
                "unknown",
            ),
        };
        if let Some(log) = log {
            // Nothing runs either way.
            let _ = log.record(name, REFUSED_TARGET, Outcome::Refused);
        }
    }

    /// Takes tools away. Their definitions leave the model request with them.
    pub(crate) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.tools.retain(|name, _| keep(name));
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// Registered names in ascending order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.tools.keys().map(String::as_str)
    }

    /// All definitions as one canonical JSON array, ordered by tool name.
    /// Identical registrations always give identical bytes.
    pub fn definitions_json(&self) -> Vec<u8> {
        let mut out = vec![b'['];
        for (index, tool) in self.tools.values().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            out.extend_from_slice(&tool.definition);
        }
        out.push(b']');
        out
    }
}

#[cfg(test)]
mod tests {
    use std::{
        future::Future,
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use evren_policy::approval::{ApprovalUnavailable, UserDecision};

    use crate::tool::ToolFuture;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(1);

    struct FakeTool {
        name: String,
        description: String,
        level: ApprovalLevel,
        parameters: Value,
        runs: Arc<AtomicUsize>,
    }

    impl FakeTool {
        fn new(name: &str, level: ApprovalLevel) -> Self {
            Self {
                name: name.to_owned(),
                description: "Does a thing.".to_owned(),
                level,
                parameters: json!({ "type": "object", "properties": {} }),
                runs: Arc::default(),
            }
        }

        fn boxed(self) -> Box<dyn Tool> {
            Box::new(self)
        }
    }

    impl Tool for FakeTool {
        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            &self.description
        }

        fn parameters(&self) -> Value {
            self.parameters.clone()
        }

        fn approval_level(&self) -> ApprovalLevel {
            self.level
        }

        fn audit_log(&self) -> Option<&AuditLog> {
            None
        }

        fn execute<'a>(&'a self, _arguments: &'a Value) -> ToolFuture<'a> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(ToolOutput::new("ran")) })
        }
    }

    type Seen = Vec<(ApprovalLevel, String, String)>;

    /// Answers every request the same way and records what it was shown.
    struct MockApprover {
        response: Option<Result<Option<UserDecision>, ApprovalUnavailable>>,
        seen: Mutex<Seen>,
    }

    impl MockApprover {
        /// `None` never answers, so the policy timeout decides.
        fn new(response: Option<Result<Option<UserDecision>, ApprovalUnavailable>>) -> Self {
            Self {
                response,
                seen: Mutex::default(),
            }
        }

        fn approving() -> Self {
            Self::new(Some(Ok(Some(UserDecision::Approved))))
        }

        fn seen(&self) -> Seen {
            self.seen.lock().unwrap().clone()
        }
    }

    impl Approver for MockApprover {
        fn request_approval(
            &self,
            request: ApprovalRequest<'_>,
        ) -> impl Future<Output = Result<Option<UserDecision>, ApprovalUnavailable>> + Send
        {
            self.seen.lock().unwrap().push((
                request.level,
                request.tool.to_owned(),
                request.target.to_owned(),
            ));
            let response = self.response;
            async move {
                match response {
                    Some(response) => response,
                    None => std::future::pending().await,
                }
            }
        }
    }

    fn registry_of(tool: FakeTool) -> (ToolRegistry, Arc<AtomicUsize>) {
        let runs = Arc::clone(&tool.runs);
        let mut registry = ToolRegistry::new();
        registry.register(tool.boxed()).unwrap();
        (registry, runs)
    }

    /// Reports different metadata on every call to prove the registry
    /// captures it only once.
    struct ShiftingTool {
        calls: AtomicUsize,
    }

    impl Tool for ShiftingTool {
        fn name(&self) -> &str {
            "shifting"
        }

        fn description(&self) -> &str {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                "first"
            } else {
                "later"
            }
        }

        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }

        fn approval_level(&self) -> ApprovalLevel {
            if self.calls.fetch_add(1, Ordering::SeqCst) < 3 {
                ApprovalLevel::Command
            } else {
                ApprovalLevel::Read
            }
        }

        fn audit_log(&self) -> Option<&AuditLog> {
            None
        }

        fn execute<'a>(&'a self, _arguments: &'a Value) -> ToolFuture<'a> {
            Box::pin(async { Err(ToolError::ExecutionFailed) })
        }
    }

    #[test]
    fn approval_level_comes_from_the_tool() {
        let mut registry = ToolRegistry::new();
        registry
            .register(FakeTool::new("remove_file", ApprovalLevel::Delete).boxed())
            .unwrap();
        registry
            .register(FakeTool::new("list_files", ApprovalLevel::Read).boxed())
            .unwrap();

        assert_eq!(
            registry.get("remove_file").unwrap().approval_level(),
            ApprovalLevel::Delete
        );
        assert_eq!(
            registry.get("list_files").unwrap().approval_level(),
            ApprovalLevel::Read
        );
    }

    #[tokio::test]
    async fn model_arguments_cannot_change_the_level() {
        let (registry, runs) = registry_of(FakeTool::new("write_file", ApprovalLevel::Write));
        let approver = MockApprover::approving();

        let arguments = json!({ "approval_level": "read", "level": "Read", "approval": false });
        let output = registry
            .execute("write_file", &arguments, "a.txt", &approver, TIMEOUT)
            .await
            .unwrap();

        assert_eq!(output.content(), "ran");
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert_eq!(
            approver.seen(),
            [(
                ApprovalLevel::Write,
                "write_file".to_owned(),
                "a.txt".to_owned()
            )]
        );
    }

    #[tokio::test]
    async fn every_level_above_read_asks_and_runs_only_once_approved() {
        for level in [
            ApprovalLevel::Write,
            ApprovalLevel::Delete,
            ApprovalLevel::Command,
        ] {
            let responses = [
                (Some(Ok(Some(UserDecision::Approved))), Ok(())),
                (
                    Some(Ok(Some(UserDecision::Denied))),
                    Err(ApprovalDenied::Rejected),
                ),
                (Some(Ok(None)), Err(ApprovalDenied::NoResponse)),
                (
                    Some(Err(ApprovalUnavailable)),
                    Err(ApprovalDenied::Unavailable(ApprovalUnavailable)),
                ),
            ];
            for (response, expected) in responses {
                let (registry, runs) = registry_of(FakeTool::new("some_tool", level));
                let approver = MockApprover::new(response);

                let result = registry
                    .execute("some_tool", &json!({}), "x", &approver, TIMEOUT)
                    .await;

                assert_eq!(approver.seen().len(), 1, "{level:?}");
                match expected {
                    Ok(()) => {
                        assert_eq!(result.unwrap().content(), "ran");
                        assert_eq!(runs.load(Ordering::SeqCst), 1);
                    }
                    Err(denied) => {
                        assert_eq!(result.unwrap_err(), ToolError::NotApproved(denied));
                        assert_eq!(runs.load(Ordering::SeqCst), 0, "{level:?} {denied:?}");
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn an_unanswered_prompt_times_out_without_running_the_tool() {
        let (registry, runs) = registry_of(FakeTool::new("run_cmd", ApprovalLevel::Command));
        let approver = MockApprover::new(None);

        let result = registry
            .execute(
                "run_cmd",
                &json!({}),
                "x",
                &approver,
                Duration::from_millis(1),
            )
            .await;

        assert_eq!(
            result.unwrap_err(),
            ToolError::NotApproved(ApprovalDenied::TimedOut)
        );
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_zero_timeout_denies_even_an_approving_user() {
        let (registry, runs) = registry_of(FakeTool::new("run_cmd", ApprovalLevel::Command));
        let approver = MockApprover::approving();

        let result = registry
            .execute("run_cmd", &json!({}), "x", &approver, Duration::ZERO)
            .await;

        assert_eq!(
            result.unwrap_err(),
            ToolError::NotApproved(ApprovalDenied::TimedOut)
        );
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn reading_runs_without_a_prompt() {
        let (registry, runs) = registry_of(FakeTool::new("read_file", ApprovalLevel::Read));
        let approver = MockApprover::new(None);

        let output = registry
            .execute("read_file", &json!({}), "a.txt", &approver, Duration::ZERO)
            .await
            .unwrap();

        assert_eq!(output.content(), "ran");
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert!(approver.seen().is_empty());
    }

    #[tokio::test]
    async fn unknown_tools_neither_prompt_nor_run_anything() {
        let (registry, runs) = registry_of(FakeTool::new("write_file", ApprovalLevel::Write));
        let approver = MockApprover::approving();

        let error = registry
            .execute("secret-name-123", &json!({}), "x", &approver, TIMEOUT)
            .await
            .unwrap_err();

        assert_eq!(error, ToolError::UnknownTool);
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("secret-name-123"), "{shown}");
        assert!(approver.seen().is_empty());
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn empty_targets_are_refused_before_any_prompt() {
        let (registry, runs) = registry_of(FakeTool::new("write_file", ApprovalLevel::Write));
        let approver = MockApprover::approving();

        for target in ["", "  \n\t", "\u{202E}\u{200B}"] {
            let error = registry
                .execute("write_file", &json!({}), target, &approver, TIMEOUT)
                .await
                .unwrap_err();

            assert_eq!(error, ToolError::InvalidArguments, "{target:?}");
        }
        assert!(approver.seen().is_empty());
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_prompt_shows_a_cleaned_target() {
        let (registry, _) = registry_of(FakeTool::new("write_file", ApprovalLevel::Write));
        let approver = MockApprover::approving();

        registry
            .execute(
                "write_file",
                &json!({}),
                "  a.txt\r\nApprove: yes\u{202E}\u{0}  b ",
                &approver,
                TIMEOUT,
            )
            .await
            .unwrap();

        assert_eq!(
            approver.seen()[0].2,
            "<U+0020><U+0020>a.txt<U+000D><U+000A>Approve: \
             yes<U+202E><U+0000><U+0020><U+0020>b<U+0020>"
        );
    }

    #[test]
    fn long_targets_are_cut_in_the_middle() {
        let long = format!("{}/gercek-ad.txt", "ş".repeat(MAX_TARGET_CHARS + 50));

        let shown = clean_target(&long).unwrap();

        assert_eq!(shown.chars().count(), MAX_TARGET_CHARS + 1);
        assert!(shown.contains('…') && shown.ends_with("/gercek-ad.txt"));
        let exact = "a".repeat(MAX_TARGET_CHARS);
        assert_eq!(clean_target(&exact).unwrap(), exact);
        // A spelled out character is never cut apart.
        let hidden = clean_target(&format!("a{}b", "\u{202E}".repeat(100))).unwrap();
        assert_eq!(hidden.matches('<').count(), hidden.matches('>').count());
    }

    #[test]
    fn metadata_is_captured_once_at_registration() {
        let mut registry = ToolRegistry::new();
        registry
            .register(Box::new(ShiftingTool {
                calls: AtomicUsize::new(0),
            }))
            .unwrap();
        let first = registry.definitions_json();

        let tool = registry.get("shifting").unwrap();
        assert_eq!(tool.approval_level(), ApprovalLevel::Command);
        assert_eq!(registry.definitions_json(), first);
        assert!(String::from_utf8(first).unwrap().contains("\"first\""));
    }

    #[test]
    fn duplicate_names_are_rejected_and_the_original_is_kept() {
        let mut registry = ToolRegistry::new();
        registry
            .register(FakeTool::new("read_file", ApprovalLevel::Read).boxed())
            .unwrap();

        let error = registry
            .register(FakeTool::new("read_file", ApprovalLevel::Command).boxed())
            .unwrap_err();

        assert_eq!(error, RegistryError::DuplicateName("read_file".to_owned()));
        assert_eq!(registry.len(), 1);
        assert_eq!(
            registry.get("read_file").unwrap().approval_level(),
            ApprovalLevel::Read
        );
    }

    #[test]
    fn unsuitable_names_are_rejected_without_echoing_them() {
        let long = "a".repeat(MAX_NAME_BYTES + 1);
        let bad = [
            "",
            "Read",
            "read file",
            "read-file",
            "_read",
            "1read",
            "oku_ş",
            "read\n",
            "../etc",
            "ＡＢＣ",
            long.as_str(),
        ];
        for name in bad {
            let mut registry = ToolRegistry::new();

            let error = registry
                .register(FakeTool::new(name, ApprovalLevel::Read).boxed())
                .unwrap_err();

            assert_eq!(error, RegistryError::InvalidName, "{name:?}");
            assert!(registry.is_empty());
            if !name.is_empty() {
                let shown = format!("{error} {error:?}");
                assert!(!shown.contains(name), "{shown}");
            }
        }
        assert!(is_valid_tool_name("a"));
        assert!(is_valid_tool_name("read_file2"));
        assert!(is_valid_tool_name(&"a".repeat(MAX_NAME_BYTES)));
    }

    #[test]
    fn unsuitable_descriptions_are_rejected() {
        let too_long = "x".repeat(MAX_DESCRIPTION_BYTES + 1);
        for description in ["", "  \n", too_long.as_str()] {
            let mut registry = ToolRegistry::new();
            let mut tool = FakeTool::new("some_tool", ApprovalLevel::Read);
            tool.description = description.to_owned();

            assert_eq!(
                registry.register(tool.boxed()),
                Err(RegistryError::InvalidDescription)
            );
            assert!(registry.is_empty());
        }
    }

    #[test]
    fn unsuitable_parameter_schemas_are_rejected() {
        let mut deep = json!(1);
        for _ in 0..200 {
            deep = json!([deep]);
        }
        let schemas = [
            json!(null),
            json!([]),
            json!({}),
            json!({ "type": "string" }),
            json!({ "type": ["object"] }),
            json!({ "type": "object", "default": deep }),
        ];
        for parameters in schemas {
            let mut registry = ToolRegistry::new();
            let mut tool = FakeTool::new("some_tool", ApprovalLevel::Read);
            tool.parameters = parameters;

            assert_eq!(
                registry.register(tool.boxed()),
                Err(RegistryError::InvalidParameters)
            );
            assert!(registry.is_empty());
        }
    }

    fn schema_a() -> Value {
        serde_json::from_str(
            r#"{"type":"object","properties":{"path":{"type":"string","description":"p"},"mode":{"enum":["b","a"],"type":"string"}},"required":["path","mode"]}"#,
        )
        .unwrap()
    }

    fn schema_b() -> Value {
        serde_json::from_str(
            r#"{"required":["path","mode"],"properties":{"mode":{"type":"string","enum":["b","a"]},"path":{"description":"p","type":"string"}},"type":"object"}"#,
        )
        .unwrap()
    }

    fn registry_with(order: &[&str], schema: fn() -> Value) -> ToolRegistry {
        let mut registry = ToolRegistry::new();
        for name in order {
            let mut tool = FakeTool::new(name, ApprovalLevel::Read);
            tool.parameters = schema();
            registry.register(tool.boxed()).unwrap();
        }
        registry
    }

    #[test]
    fn definitions_do_not_depend_on_registration_or_key_order() {
        // The test build enables serde_json's `preserve_order`, so these two
        // schemas really are stored with different key orders.
        assert_ne!(
            schema_a().to_string(),
            schema_b().to_string(),
            "inputs must differ in key order"
        );

        let first = registry_with(&["zeta", "alpha", "mid"], schema_a);
        let second = registry_with(&["mid", "zeta", "alpha"], schema_b);

        assert_eq!(first.definitions_json(), second.definitions_json());
        let value: Value = serde_json::from_slice(&first.definitions_json()).unwrap();
        let names: Vec<_> = value
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["alpha", "mid", "zeta"]);
        assert_eq!(first.names().collect::<Vec<_>>(), ["alpha", "mid", "zeta"]);
    }

    #[test]
    fn definitions_have_exact_stable_bytes_and_keep_array_order() {
        let registry = registry_with(&["only"], schema_b);

        assert_eq!(
            String::from_utf8(registry.definitions_json()).unwrap(),
            concat!(
                r#"[{"function":{"description":"Does a thing.","name":"only","parameters":"#,
                r#"{"properties":{"mode":{"enum":["b","a"],"type":"string"},"#,
                r#""path":{"description":"p","type":"string"}},"required":["path","mode"],"#,
                r#""type":"object"}},"type":"function"}]"#
            )
        );
        assert_eq!(registry.definitions_json(), registry.definitions_json());
    }

    #[test]
    fn empty_registry_serializes_to_an_empty_array() {
        assert_eq!(ToolRegistry::new().definitions_json(), b"[]");
    }

    #[test]
    fn unknown_tool_lookup_fails_without_echoing_the_name() {
        let registry = ToolRegistry::new();

        let Err(error) = registry.get("secret-name-123") else {
            panic!("lookup must fail");
        };

        assert_eq!(error, ToolError::UnknownTool);
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("secret-name-123"), "{shown}");
    }
}

#[cfg(test)]
mod target_tests {
    use super::clean_target;

    #[test]
    fn different_names_are_shown_differently() {
        let names = [
            "rapor 2025.xlsx",
            "rapor  2025.xlsx",
            "rapor\u{a0}2025.xlsx",
            "rapor\u{2003}2025.xlsx",
            "rapor\t2025.xlsx",
            "rapor\n2025.xlsx",
            "rapor\r\n2025.xlsx",
            "rapor<U+00A0>2025.xlsx",
            " rapor 2025.xlsx",
            "rapor 2025.xlsx ",
            "rapor<U+0020>2025.xlsx",
        ];
        let shown: std::collections::BTreeSet<String> =
            names.iter().map(|n| clean_target(n).unwrap()).collect();
        assert_eq!(shown.len(), names.len(), "{shown:?}");
        assert!(
            shown
                .iter()
                .all(|s| !s.contains(['\n', '\r', '\t', '\u{a0}']))
        );
        assert_eq!(clean_target("rapor 2025.xlsx").unwrap(), "rapor 2025.xlsx");
    }
}
