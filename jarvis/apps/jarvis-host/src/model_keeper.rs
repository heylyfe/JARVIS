use jarvis_core::{CancelToken, CoreError, JarvisCore, Language};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// How often to look if the model is still loaded, such as after it crashed.
const CHECK: Duration = Duration::from_secs(30);
/// The wait after a failed load; it doubles up to `LAST_RETRY`.
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(300);

/// Keeps the language model loaded, except while the PC needs its memory.
/// Loading takes seconds, so it happens on a thread of its own.
pub(crate) struct ModelKeeper {
    resting: Arc<AtomicBool>,
    /// Stops a load that is under way, so a game never waits for it.
    loading: Arc<Mutex<CancelToken>>,
    changes: Mutex<Option<Sender<()>>>,
    worker: Option<JoinHandle<()>>,
}

impl ModelKeeper {
    pub(crate) fn start(core: Arc<Mutex<JarvisCore>>, language: Language) -> Result<Self, String> {
        // The host has not looked yet if a game is running.
        let resting = Arc::new(AtomicBool::new(true));
        let loading = Arc::new(Mutex::new(CancelToken::new()));
        let (sender, changes) = mpsc::channel();
        let worker = {
            let (resting, loading) = (Arc::clone(&resting), Arc::clone(&loading));
            thread::Builder::new()
                .name("jarvis-model".to_string())
                .spawn(move || keep(&core, language, &resting, &loading, &changes))
                .map_err(|error| format!("cannot start the model thread: {error}"))?
        };
        Ok(Self {
            resting,
            loading,
            changes: Mutex::new(Some(sender)),
            worker: Some(worker),
        })
    }

    pub(crate) fn resting(&self) -> bool {
        self.resting.load(Ordering::SeqCst)
    }

    /// True when this changed something.
    pub(crate) fn rest(&self, rest: bool) -> bool {
        if self.resting.swap(rest, Ordering::SeqCst) == rest {
            return false;
        }
        if rest {
            self.stop_loading();
        }
        if let Ok(changes) = self.changes.lock() {
            let _ = changes.as_ref().map(|changes| changes.send(()));
        }
        true
    }

    fn stop_loading(&self) {
        if let Ok(loading) = self.loading.lock() {
            loading.cancel();
        }
    }

    pub(crate) fn stop(&self) {
        self.resting.store(true, Ordering::SeqCst);
        self.stop_loading();
        if let Ok(mut changes) = self.changes.lock() {
            changes.take();
        }
    }
}

impl Drop for ModelKeeper {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn keep(
    core: &Mutex<JarvisCore>,
    language: Language,
    resting: &AtomicBool,
    loading: &Mutex<CancelToken>,
    changes: &Receiver<()>,
) {
    let mut last_error = String::new();
    let (mut wait, mut retry) = (CHECK, FIRST_RETRY);
    loop {
        match changes.recv_timeout(wait) {
            Ok(()) => while changes.try_recv().is_ok() {},
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // The token is in place before the check, so a game that starts now
        // either shows up in the check or cancels the token.
        let cancel = CancelToken::new();
        match loading.lock() {
            Ok(mut loading) => *loading = cancel.clone(),
            Err(_) => return,
        }
        let rest = resting.load(Ordering::SeqCst);
        let Ok(mut core) = core.lock() else { return };
        let result = core
            .rest_models(rest, &CancelToken::new())
            .and_then(|_| match rest {
                true => Ok(false),
                false => core.warm_up_model(language, &cancel),
            });
        wait = CHECK;
        match result {
            Ok(_) => {
                retry = FIRST_RETRY;
                last_error.clear();
            }
            Err(CoreError::Cancelled) => {}
            Err(error) => {
                wait = retry;
                retry = (retry * 2).min(LAST_RETRY);
                let error = error.to_string();
                if error != last_error {
                    eprintln!("jarvis-host: the language model is not ready: {error}");
                    last_error = error;
                }
            }
        }
    }
}
