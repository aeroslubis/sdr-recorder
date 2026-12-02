//! Hourly background retention worker purging expired or over-quota unstarred recordings.

use std::time::Duration;

use sdr_core::config::AppConfig;
use sdr_core::db::{get_system_settings, open_connection};
use sdr_core::storage::retention::{run_retention_purge, PurgeSummary};
use tokio::task::JoinHandle;
use tokio::time::{interval, MissedTickBehavior};

const RETENTION_INTERVAL: Duration = Duration::from_secs(3600);

/// Execute one retention purge pass against SQLite and the recordings directory.
pub async fn run_retention_once(config: &AppConfig) -> anyhow::Result<PurgeSummary> {
    let cfg = config.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open_connection(&cfg.db_path)?;
        let settings = get_system_settings(&conn)?;
        run_retention_purge(
            &conn,
            &cfg.storage_dir,
            settings.retention_days,
            settings.max_disk_usage_percent,
        )
    })
    .await?
}

/// Spawn the hourly background retention task (intended for `test_mode == false`).
pub fn spawn_retention_worker(config: AppConfig) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = interval(RETENTION_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            ticker.tick().await;
            match run_retention_once(&config).await {
                Ok(summary) if summary.total_deleted > 0 => {
                    tracing::info!(
                        deleted_by_age = summary.deleted_by_age,
                        deleted_by_quota = summary.deleted_by_quota,
                        freed_bytes = summary.freed_bytes,
                        "retention worker purged expired recordings"
                    );
                }
                Ok(_) => {
                    tracing::debug!("retention worker sweep completed (0 deleted)");
                }
                Err(err) => {
                    tracing::warn!(error = %err, "retention worker sweep failed");
                }
            }
        }
    })
}
