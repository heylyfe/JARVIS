use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::input::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextMessage {
    pub role: MessageRole,
    pub text: String,
    pub language: Language,
}

#[derive(Clone, Debug)]
pub struct ConversationContext {
    messages: VecDeque<ContextMessage>,
    max_messages: usize,
    max_bytes: usize,
    bytes: usize,
}

impl Default for ConversationContext {
    fn default() -> Self {
        Self {
            messages: VecDeque::new(),
            max_messages: 32,
            max_bytes: 32 * 1024,
            bytes: 0,
        }
    }
}

impl ConversationContext {
    pub fn push_user(&mut self, text: String, language: Language) {
        self.push(MessageRole::User, text, language);
    }

    pub fn push_assistant(&mut self, text: String, language: Language) {
        self.push(MessageRole::Assistant, text, language);
    }

    fn push(&mut self, role: MessageRole, text: String, language: Language) {
        self.bytes = self.bytes.saturating_add(text.len());
        self.messages.push_back(ContextMessage { role, text, language });
        self.enforce_bounds();
    }

    fn enforce_bounds(&mut self) {
        while self.messages.len() > self.max_messages || self.bytes > self.max_bytes {
            let Some(removed) = self.messages.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(removed.text.len());
        }
    }

    pub fn recent(&self, max_bytes: usize) -> Vec<ContextMessage> {
        recent_messages(self.messages.iter(), max_bytes)
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn clear(&mut self) {
        self.messages.clear();
        self.bytes = 0;
    }
}

pub(crate) fn recent_messages<'a>(
    messages: impl DoubleEndedIterator<Item = &'a ContextMessage>,
    max_bytes: usize,
) -> Vec<ContextMessage> {
    let mut bytes = 0usize;
    let mut selected = Vec::new();
    for message in messages.rev() {
        let next = bytes.saturating_add(message.text.len());
        if next > max_bytes {
            break;
        }
        bytes = next;
        selected.push(message.clone());
    }
    selected.reverse();
    selected
}
