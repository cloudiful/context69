//! Standalone entry for the audited task-artifact maintenance tool.
//!
//! `context69 task-artifacts` runs the same shared implementation from the
//! application binary; this wrapper exists for development use. It owns only
//! the process exit status and the `fatal:` prefix.

#[tokio::main]
async fn main() {
    if let Err(error) =
        context69::services::library::artifact_backfill::run_cli(std::env::args().skip(1)).await
    {
        eprintln!("fatal: {error:#}");
        std::process::exit(1);
    }
}
