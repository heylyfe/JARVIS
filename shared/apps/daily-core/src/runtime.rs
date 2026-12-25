use crate::app::{Config, Daily, DailyError};
use notifications_core::settings::default_config;
use notifications_core::{Notifier, PolicyState};

#[cfg(windows)]
use notifications_core::ActivitySource;

#[cfg(not(windows))]
use notifications_core::{FakeBackend, FixedActivity, FixedPresence, SystemPresence};

#[cfg(not(windows))]
pub type SystemBackend = FakeBackend;

#[cfg(windows)]
pub type SystemBackend = notifications_core::windows::ToastBackend;

/// What pop-ups go by. Without Session nothing is known, and all is as usual.
pub fn activity(gaming: Option<bool>) -> PolicyState {
    match gaming {
        Some(true) => PolicyState::Gaming,
        _ => PolicyState::Normal,
    }
}

/// Session's word at the moment of each pop-up.
#[cfg(windows)]
struct FromSession;

#[cfg(windows)]
impl ActivitySource for FromSession {
    fn policy_state(&self) -> PolicyState {
        activity(session_core::gaming())
    }
}

pub fn system_notifier() -> Result<Notifier<SystemBackend>, DailyError> {
    #[cfg(not(windows))]
    {
        Ok(Notifier::new(
            default_config(),
            FakeBackend::default(),
            Box::new(FixedActivity(PolicyState::Normal)),
            Box::new(FixedPresence(SystemPresence::Available)),
        ))
    }
    #[cfg(windows)]
    {
        session_core::listen(|_| {});
        let backend = notifications_core::windows::ToastBackend::new(
            notifications_core::windows::DEFAULT_AUMID,
        )
        .map_err(|error| DailyError(error.to_string()))?;
        Ok(Notifier::new(
            default_config(),
            backend,
            Box::new(FromSession),
            Box::new(notifications_core::windows::WindowsPresence),
        ))
    }
}

pub fn system_app() -> Result<Daily<SystemBackend>, DailyError> {
    Daily::load(Config::for_user(), system_notifier()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_game_makes_it_quiet() {
        assert_eq!(activity(Some(true)), PolicyState::Gaming);
        assert_eq!(activity(Some(false)), PolicyState::Normal);
        assert_eq!(activity(None), PolicyState::Normal);
    }
}
