use notifications_core::PolicyState;
pub use notifications_core::{ActivityPoll, FixedActivity, ResourceEngineActivity};
use session_core::Performance;

/// What the other apps go by counts here too. JARVIS's own sensors stay: they
/// also see low memory, and work without Session.
pub struct WithSession<A, G, M> {
    own: A,
    gaming: G,
    mode: M,
}

impl<A, G, M> WithSession<A, G, M>
where
    A: ActivityPoll,
    G: Fn() -> Option<bool>,
    M: Fn() -> Performance,
{
    pub fn new(own: A, gaming: G, mode: M) -> Self {
        Self { own, gaming, mode }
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
        Ok(match (self.own.poll()?, (self.mode)()) {
            // The user wants the model there, also for a game. Low memory still
            // lets it go.
            (PolicyState::Normal | PolicyState::Gaming, Performance::Ai) => PolicyState::Normal,
            (PolicyState::Normal, _) if game => PolicyState::Gaming,
            // The model rests, and the talk key still works.
            (PolicyState::Normal, Performance::Minimal) => PolicyState::Standby,
            (state, _) => state,
        })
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
