//! Decide whether a single tool action may proceed.

use std::{future::Future, time::Duration};

use thiserror::Error;
use tokio::time::{Instant, timeout_at};

/// The policy level assigned by the tool implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalLevel {
    Read,
    Write,
    Delete,
    Command,
}

/// Details for a local user prompt. Supply a display-safe target without secrets.
pub struct ApprovalRequest<'a> {
    pub level: ApprovalLevel,
    pub tool: &'a str,
    pub target: &'a str,
    /// Everything the action would write or send, several lines, to be offered
    /// in full before the answer. May quote file content: never log it.
    pub details: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserDecision {
    Approved,
    Denied,
}

/// The local approval interface failed to collect a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("Onay isteği tamamlanamadı.")]
pub struct ApprovalUnavailable;

/// Collects an explicit response to the current request from the local user.
pub trait Approver {
    /// Return `Ok(None)` if the prompt closes without a response.
    /// The policy may drop this future on timeout. Discard late responses.
    fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> impl Future<Output = Result<Option<UserDecision>, ApprovalUnavailable>> + Send;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ApprovalDenied {
    #[error("İşlem için onay verilmedi.")]
    Rejected,
    #[error("Onay isteği yanıtlanmadı.")]
    NoResponse,
    #[error("Onay isteğinin süresi doldu.")]
    TimedOut,
    #[error(transparent)]
    Unavailable(#[from] ApprovalUnavailable),
}

/// Check a single action before execution. A successful check applies only to
/// the action described in this request.
///
/// Actions requiring user consent must be checked in a Tokio runtime with time
/// enabled. The approver must yield while awaiting input.
pub async fn check_approval(
    request: ApprovalRequest<'_>,
    approver: &impl Approver,
    response_timeout: Duration,
) -> Result<(), ApprovalDenied> {
    match request.level {
        ApprovalLevel::Read => return Ok(()),
        ApprovalLevel::Write | ApprovalLevel::Delete | ApprovalLevel::Command => {}
    }

    let now = Instant::now();
    let deadline = now
        .checked_add(response_timeout)
        .filter(|deadline| *deadline > now)
        .ok_or(ApprovalDenied::TimedOut)?;
    let response = timeout_at(deadline, approver.request_approval(request))
        .await
        .map_err(|_| ApprovalDenied::TimedOut)?;

    // An approval can become ready on the same poll as the deadline.
    if Instant::now() >= deadline {
        return Err(ApprovalDenied::TimedOut);
    }

    match response? {
        Some(UserDecision::Approved) => Ok(()),
        Some(UserDecision::Denied) => Err(ApprovalDenied::Rejected),
        None => Err(ApprovalDenied::NoResponse),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, future::pending};

    const RESPONSE_TIMEOUT: Duration = Duration::from_secs(1);

    struct MockApprover {
        calls: Cell<usize>,
        response: Option<Result<Option<UserDecision>, ApprovalUnavailable>>,
    }

    impl MockApprover {
        fn new(response: Option<Result<Option<UserDecision>, ApprovalUnavailable>>) -> Self {
            Self {
                calls: Cell::new(0),
                response,
            }
        }
    }

    impl Approver for MockApprover {
        fn request_approval(
            &self,
            request: ApprovalRequest<'_>,
        ) -> impl Future<Output = Result<Option<UserDecision>, ApprovalUnavailable>> + Send
        {
            self.calls.set(self.calls.get() + 1);
            assert_eq!(request.tool, "test_tool");
            assert_eq!(request.target, "sample.txt");
            let response = self.response;
            async move {
                match response {
                    Some(response) => response,
                    None => pending().await,
                }
            }
        }
    }

    fn request(level: ApprovalLevel) -> ApprovalRequest<'static> {
        ApprovalRequest {
            level,
            tool: "test_tool",
            target: "sample.txt",
            details: None,
        }
    }

    #[tokio::test]
    async fn reading_does_not_prompt() {
        let approver = MockApprover::new(None);
        assert_eq!(
            check_approval(request(ApprovalLevel::Read), &approver, Duration::ZERO).await,
            Ok(())
        );
        assert_eq!(approver.calls.get(), 0);
    }

    #[tokio::test]
    async fn write_delete_and_command_each_require_explicit_consent() {
        for level in [
            ApprovalLevel::Write,
            ApprovalLevel::Delete,
            ApprovalLevel::Command,
        ] {
            for (response, expected) in [
                (Ok(Some(UserDecision::Approved)), Ok(())),
                (
                    Ok(Some(UserDecision::Denied)),
                    Err(ApprovalDenied::Rejected),
                ),
                (Ok(None), Err(ApprovalDenied::NoResponse)),
                (
                    Err(ApprovalUnavailable),
                    Err(ApprovalDenied::Unavailable(ApprovalUnavailable)),
                ),
            ] {
                let approver = MockApprover::new(Some(response));
                assert_eq!(
                    check_approval(request(level), &approver, RESPONSE_TIMEOUT).await,
                    expected
                );
                assert_eq!(approver.calls.get(), 1);
            }
        }
    }

    #[tokio::test]
    async fn pending_prompt_times_out() {
        let approver = MockApprover::new(None);
        assert_eq!(
            check_approval(
                request(ApprovalLevel::Write),
                &approver,
                Duration::from_millis(1)
            )
            .await,
            Err(ApprovalDenied::TimedOut)
        );
        assert_eq!(approver.calls.get(), 1);
    }

    #[tokio::test]
    async fn expired_deadline_rejects_even_an_approving_backend() {
        let approver = MockApprover::new(Some(Ok(Some(UserDecision::Approved))));
        assert_eq!(
            check_approval(request(ApprovalLevel::Command), &approver, Duration::ZERO).await,
            Err(ApprovalDenied::TimedOut)
        );
        assert_eq!(approver.calls.get(), 0);
    }
}
