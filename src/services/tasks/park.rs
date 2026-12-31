use std::{future::Future, sync::Arc};

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub(super) struct ParkState {
    shutdown: CancellationToken,
    parked: watch::Sender<bool>,
}

tokio::task_local! {
    static CLAIM: Arc<ParkState>;
}

impl ParkState {
    pub(super) fn new(shutdown: CancellationToken) -> Arc<Self> {
        let (parked, _) = watch::channel(false);
        Arc::new(Self { shutdown, parked })
    }

    pub(super) async fn wait_parked(&self) {
        let mut parked = self.parked.subscribe();
        while !*parked.borrow_and_update() {
            if parked.changed().await.is_err() {
                return;
            }
        }
    }
}

pub(super) async fn scope<F: Future>(state: Arc<ParkState>, work: F) -> F::Output {
    CLAIM.scope(state, work).await
}

pub(super) async fn checkpoint() {
    let state = CLAIM.try_with(Arc::clone).ok();
    if let Some(state) = state {
        state.shutdown.cancelled().await;
        state.parked.send_replace(true);
        std::future::pending::<()>().await;
    } else {
        std::future::pending::<()>().await;
    }
}

pub(super) async fn interruptible<F: Future>(future: F) -> F::Output {
    tokio::select! {
        biased;
        () = checkpoint() => unreachable!(),
        value = future => value,
    }
}

pub(super) async fn park_if_shutdown() {
    if CLAIM
        .try_with(|state| state.shutdown.is_cancelled())
        .unwrap_or(false)
    {
        checkpoint().await;
    }
}
