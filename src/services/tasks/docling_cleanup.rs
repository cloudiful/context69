use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, Utc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::TaskService;
use crate::docling::DoclingClient;
use crate::docling::client::{
    REMOTE_OP_TIMEOUT, RemoteCancelOutcome as Cancel, RemoteStatusOutcome as Status,
};

const CLAIM_LIMIT: i64 = 16;
const PASS_LIMIT: Duration = Duration::from_secs(30);

fn backoff(attempt: i32) -> chrono::Duration {
    chrono::Duration::seconds(
        30_i64
            .saturating_mul(1_i64 << attempt.saturating_sub(1).clamp(0, 5))
            .min(900),
    )
}

struct Settlement {
    status: &'static str,
    outcome: Option<String>,
    error: Option<&'static str>,
}

impl Settlement {
    fn new(status: &'static str, outcome: Option<String>, error: Option<&'static str>) -> Self {
        Self {
            status,
            outcome,
            error,
        }
    }
}

fn cancel_result(observation: Cancel) -> Settlement {
    match observation {
        Cancel::Terminal { observed_status } => {
            Settlement::new("done", Some(observed_status), None)
        }
        Cancel::AwaitingTerminal | Cancel::NotFound => {
            Settlement::new("awaiting_terminal", None, None)
        }
        Cancel::Unsupported => Settlement::new(
            "unsupported",
            None,
            Some("Remote cancellation requires unsupported authentication"),
        ),
        Cancel::UnsupportedCapability => Settlement::new(
            "unsupported",
            None,
            Some("Remote cancellation is not supported by this endpoint"),
        ),
        Cancel::Retryable | Cancel::Failed => Settlement::new(
            "pending",
            None,
            Some("Remote cancellation was not confirmed"),
        ),
    }
}

fn status_result(observation: Status) -> Settlement {
    match observation {
        Status::Observed {
            task_status,
            is_terminal: true,
            ..
        } => Settlement::new("done", Some(task_status), None),
        Status::Observed { .. } => Settlement::new("awaiting_terminal", None, None),
        Status::NotFound => Settlement::new(
            "done",
            Some("not_found".into()),
            Some("Remote task not found; termination not confirmed"),
        ),
        Status::Unsupported => Settlement::new(
            "unsupported",
            None,
            Some("Remote observation requires unsupported authentication"),
        ),
        Status::Retryable | Status::Failed => Settlement::new(
            "awaiting_terminal",
            None,
            Some("Remote terminal state was not confirmed"),
        ),
    }
}

async fn observe(
    deadline: DateTime<Utc>,
    endpoint: Option<&str>,
    status: &str,
    remote_id: &str,
) -> Settlement {
    if deadline <= Utc::now() {
        return Settlement::new(
            "failed",
            None,
            Some("Cleanup deadline exceeded; remote termination unconfirmed"),
        );
    }
    let Some(endpoint) = endpoint else {
        return Settlement::new(
            "unsupported",
            None,
            Some("Submit endpoint unavailable; remote termination unconfirmed"),
        );
    };
    if status == "awaiting_terminal" {
        let outcome = match DoclingClient::with_timeout(endpoint, REMOTE_OP_TIMEOUT) {
            Ok(client) => client
                .immediate_status(remote_id)
                .await
                .unwrap_or(Status::Retryable),
            Err(_) => Status::Retryable,
        };
        return status_result(outcome);
    }
    let outcome = match DoclingClient::with_timeout(endpoint, REMOTE_OP_TIMEOUT) {
        Ok(client) => client
            .cancel_task(remote_id)
            .await
            .unwrap_or(Cancel::Retryable),
        Err(_) => Cancel::Retryable,
    };
    cancel_result(outcome)
}

async fn process_pairs<I, F>(work: I) -> Result<()>
where
    I: IntoIterator<Item = F>,
    F: std::future::Future<Output = Result<()>>,
{
    let mut work = work.into_iter().take(CLAIM_LIMIT as usize);
    while let Some(first) = work.next() {
        if let Some(second) = work.next() {
            let (a, b) = tokio::join!(first, second);
            a?;
            b?;
        } else {
            first.await?;
        }
    }
    Ok(())
}

pub(super) async fn run_once(service: &TaskService, shutdown: &CancellationToken) -> Result<()> {
    let pass = async {
        let token = Uuid::new_v4();
        let rows = service
            .db()
            .claim_docling_cleanup(CLAIM_LIMIT, token)
            .await?;
        let work = rows.into_iter().map(|row| async move {
            // An adopted same-identity mapping wins over a stale cleanup request.
            if !service
                .db()
                .docling_cleanup_claim_is_detached(row.id, token)
                .await?
            {
                return Ok::<(), anyhow::Error>(());
            }
            let result = observe(
                row.cleanup_deadline_at,
                row.endpoint_base_url.as_deref(),
                &row.status,
                &row.remote_task_id,
            )
            .await;
            let next = (Utc::now() + backoff(row.attempt_count)).min(row.cleanup_deadline_at);
            service
                .db()
                .settle_docling_cleanup(
                    row.id,
                    result.status,
                    result.outcome.as_deref(),
                    result.error,
                    next,
                    token,
                )
                .await?;
            Ok(())
        });
        process_pairs(work).await
    };
    tokio::select! {
        _ = shutdown.cancelled() => Ok(()),
        result = tokio::time::timeout(PASS_LIMIT, pass) => match result {
            Ok(result) => result,
            // Unsettled claims expire after 60s; shutdown never cancels adopted jobs.
            Err(_) => Ok(()),
        },
    }
}
