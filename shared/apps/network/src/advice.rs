#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Advice {
    pub message: String,
    pub evidence: String,
}

impl Advice {
    pub fn new(message: impl Into<String>, evidence: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            evidence: evidence.into(),
        }
    }
}
