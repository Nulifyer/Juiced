use super::{ApiError, StatusCode};
use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Limits the requests in its scope to a launch that is already running, so background work
/// never brings back a model that was unloaded in the meantime.
pub(crate) struct RunningLaunch {
    fingerprint: Arc<str>,
    ended: AtomicBool,
}

tokio::task_local! {
    static LAUNCH: Arc<RunningLaunch>;
}

impl RunningLaunch {
    /// Runs `future`, or returns `None` when a request in it found the launch gone.
    pub(crate) async fn scope<F: Future>(fingerprint: Arc<str>, future: F) -> Option<F::Output> {
        let launch = Arc::new(Self {
            fingerprint,
            ended: AtomicBool::new(false),
        });
        let output = LAUNCH.scope(launch.clone(), future).await;
        (!launch.ended.load(Ordering::Acquire)).then_some(output)
    }

    pub(super) fn admit(running: Option<&Arc<str>>) -> Result<(), ApiError> {
        LAUNCH
            .try_with(|launch| {
                if running == Some(&launch.fingerprint) {
                    return Ok(());
                }
                launch.ended.store(true, Ordering::Release);
                Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "launch_ended",
                    "The model was unloaded or reloaded before this check finished.",
                ))
            })
            .unwrap_or(Ok(()))
    }
}
