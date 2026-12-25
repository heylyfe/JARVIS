//! What Claude Code and Codex run at each event: keeps the state of the chat.
//! It never answers for you, never prints, and never fails the agent.

fn main() {
    #[cfg(windows)]
    let _ = note();
}

#[cfg(windows)]
fn note() -> Option<()> {
    use std::io::Read;
    use workspaces_app::chats::{now, Agent, ChatState, ChatStore, MAX_REPORT};
    use workspaces_app::programs;

    let agent = Agent::from_id(&std::env::args().nth(1)?)?;
    let mut report = Vec::new();
    let mut input = std::io::stdin().lock().take(MAX_REPORT);
    input.read_to_end(&mut report).ok()?;
    let report = serde_json::from_slice(&report).ok()?;
    let store = ChatStore::for_user().ok()?;
    let chat = store
        .report(agent, &report, now(), programs::caller)
        .ok()??;
    if chat.state == ChatState::NeedsYou && !chat.ended && store.cards() {
        programs::start_cards();
    }
    Some(())
}
