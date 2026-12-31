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
            max_messages: 256,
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
        if self.messages.len() > self.max_messages || self.bytes > self.max_bytes {
            self.drop_oldest_to(self.max_messages / 2, self.max_bytes / 2);
        }
    }

    /// Drops the oldest turns in one block when the prompt history is over
    /// `max_bytes`, keeping the newest half. Dropping a single turn each time
    /// would change the prompt prefix every turn and force a full prompt
    /// prefill, because llama-server can only reuse a matching prefix.
    pub fn trim_to(&mut self, max_bytes: usize) {
        if self.bytes > max_bytes {
            self.drop_oldest_to(self.max_messages, (max_bytes / 2).max(1));
        }
    }

    fn drop_oldest_to(&mut self, max_messages: usize, max_bytes: usize) {
        while self.messages.len() > max_messages || self.bytes > max_bytes {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_conversations_keep_their_prefix_until_the_byte_limit() {
        let mut context = ConversationContext::default();
        for turn in 0..20 {
            context.push_user(format!("Question {turn}"), Language::English);
            context.push_assistant(format!("Answer {turn}"), Language::English);
        }
        let history = context.recent(12 * 1024);
        assert_eq!(history.len(), 40);
        assert_eq!(history[0].text, "Question 0");
        assert_eq!(history.last().unwrap().text, "Answer 19");
    }

    #[test]
    fn an_over_budget_history_drops_old_turns_in_one_block() {
        let mut context = ConversationContext::default();
        for turn in 0..8 {
            context.push_user(format!("Question {turn}"), Language::English);
            context.push_assistant(format!("Answer {turn}"), Language::English);
        }
        let limit = 120;
        assert!(context.bytes() > limit);
        context.trim_to(limit);
        assert!(context.bytes() <= limit / 2, "{}", context.bytes());
        assert!(context.bytes() > 0);
        let kept = context.recent(limit);
        assert!(kept.last().unwrap().text.starts_with("Answer"));
        assert!(kept.len() < 16, "trimming should drop several messages");
    }
}
