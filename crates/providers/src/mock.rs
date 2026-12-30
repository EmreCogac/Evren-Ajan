//! A model that answers from a script, for tests. It sends nothing anywhere.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};

use crate::{Answer, Completion, Delta, Message, ProviderError, ProviderModel};

pub struct ScriptedModel {
    answers: Mutex<VecDeque<Answer>>,
    seen: Arc<Mutex<Vec<Vec<Message>>>>,
}

impl ScriptedModel {
    pub fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            seen: Arc::default(),
        }
    }

    /// Every request it got; stays readable after the model was handed over.
    pub fn seen(&self) -> Arc<Mutex<Vec<Vec<Message>>>> {
        Arc::clone(&self.seen)
    }
}

impl ProviderModel for ScriptedModel {
    fn model_id(&self) -> &str {
        "mock"
    }

    fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        _tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Completion<'a> {
        Box::pin(async move {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(messages.to_vec());
            let answer = self
                .answers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
                .ok_or(ProviderError::BadAnswer)?;
            on_delta(Delta::Text(&answer.text));
            Ok(answer)
        })
    }
}
