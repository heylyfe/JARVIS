use notifications_core::PolicyState;
pub use notifications_core::{ActivityPoll, FixedActivity, ResourceEngineActivity};
use session_core::Performance;

use crate::own_memory::SeenMemory;

/// What the other apps go by counts here too. JARVIS's own sensors stay: they
/// also see low memory, and work without Session.
pub struct WithSession<A, G, M> {
    own: A,
    gaming: G,
    mode: M,
    memory: Option<SeenMemory>,
    why: Option<String>,
}

impl<A, G, M> WithSession<A, G, M>
where
    A: ActivityPoll,
    G: Fn() -> Option<bool>,
    M: Fn() -> Performance,
{
    pub fn new(own: A, gaming: G, mode: M) -> Self {
        Self {
            own,
            gaming,
            mode,
            memory: None,
            why: None,
        }
    }

    /// What the sensors saw last, to say how low memory is.
    pub fn with_memory(mut self, memory: SeenMemory) -> Self {
        self.memory = Some(memory);
        self
    }

    fn reason(&self, state: PolicyState, mode: Performance) -> Option<String> {
        Some(match state {
            PolicyState::Normal => return None,
            PolicyState::Gaming => "a game is running".to_string(),
            PolicyState::Standby if mode == Performance::Minimal => {
                "Performance is set to Minimal".to_string()
            }
            PolicyState::Standby => "you have been away for 15 minutes".to_string(),
            PolicyState::Pressure => match self.memory.as_ref().and_then(SeenMemory::describe) {
                Some(seen) => format!("the PC is low on memory ({seen})"),
                None => "the PC is low on memory".to_string(),
            },
        })
    }
}

impl<A, G, M> ActivityPoll for WithSession<A, G, M>
where
    A: ActivityPoll,
    G: Fn() -> Option<bool>,
    M: Fn() -> Performance,
{
    fn poll(&mut self) -> Result<PolicyState, String> {
        let game = (self.gaming)() == Some(true);
        let mode = (self.mode)();
        let state = match (self.own.poll()?, mode) {
            // The user wants the model there, also for a game. Low memory still
            // lets it go.
            (PolicyState::Normal | PolicyState::Gaming, Performance::Ai) => PolicyState::Normal,
            (PolicyState::Normal, _) if game => PolicyState::Gaming,
            // The model rests, and the talk key still works.
            (PolicyState::Normal, Performance::Minimal) => PolicyState::Standby,
            (state, _) => state,
        };
        self.why = self.reason(state, mode);
        Ok(state)
    }

    fn why(&self) -> Option<String> {
        self.why.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_can_quiet_jarvis_but_never_hide_low_memory() {
        let poll = |own, gaming| {
            let mode = || Performance::Normal;
            WithSession::new(FixedActivity::new(own), move || gaming, mode)
                .poll()
                .unwrap()
        };
        assert_eq!(poll(PolicyState::Normal, Some(true)), PolicyState::Gaming);
        assert_eq!(
            poll(PolicyState::Pressure, Some(true)),
            PolicyState::Pressure
        );
        assert_eq!(poll(PolicyState::Standby, Some(true)), PolicyState::Standby);
        assert_eq!(poll(PolicyState::Normal, Some(false)), PolicyState::Normal);
        // Its own sensors still count, and are all there is without Session.
        assert_eq!(poll(PolicyState::Gaming, Some(false)), PolicyState::Gaming);
        assert_eq!(poll(PolicyState::Gaming, None), PolicyState::Gaming);
    }

    #[test]
    fn it_says_why_it_rests() {
        let why = |own, gaming, mode| {
            let mut activity =
                WithSession::new(FixedActivity::new(own), move || Some(gaming), move || mode);
            activity.poll().unwrap();
            activity.why()
        };
        use PolicyState::{Normal, Pressure, Standby};
        assert_eq!(why(Normal, false, Performance::Normal), None);
        assert_eq!(
            why(Normal, true, Performance::Normal).unwrap(),
            "a game is running"
        );
        assert_eq!(
            why(Pressure, false, Performance::Normal).unwrap(),
            "the PC is low on memory"
        );
        assert_eq!(
            why(Normal, false, Performance::Minimal).unwrap(),
            "Performance is set to Minimal"
        );
        assert_eq!(
            why(Standby, false, Performance::Normal).unwrap(),
            "you have been away for 15 minutes"
        );
    }

    #[test]
    fn minimal_lets_the_model_go_and_ai_keeps_it_unless_memory_is_low() {
        let poll = |own, gaming, mode| {
            WithSession::new(FixedActivity::new(own), move || Some(gaming), move || mode)
                .poll()
                .unwrap()
        };
        use PolicyState::{Gaming, Normal, Pressure, Standby};
        assert_eq!(poll(Normal, false, Performance::Minimal), Standby);
        assert_eq!(poll(Normal, true, Performance::Minimal), Gaming);
        assert_eq!(poll(Pressure, false, Performance::Minimal), Pressure);
        assert_eq!(poll(Normal, true, Performance::Ai), Normal);
        assert_eq!(poll(Gaming, false, Performance::Ai), Normal);
        assert_eq!(poll(Pressure, false, Performance::Ai), Pressure);
        assert_eq!(poll(Normal, false, Performance::Saver), Normal);
    }
}
