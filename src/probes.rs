use std::{collections::BTreeMap, fmt::Write, sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use diesel::{QueryableByName, sql_query, sql_types::BigInt};
use diesel_async::RunQueryDsl;
use futures_util::{StreamExt, stream};
use svod_kernel::{
    AppState,
    diagnostics::{Check, Probe, Status},
    error::{ApiResult, AppError},
    jobs::JobQueue,
    platform::{EnabledPlugins, Platform},
    storage::{PgPool, Storage},
};
use tokio::{sync::Semaphore, time::timeout};

pub(super) type Checks = BTreeMap<String, Vec<Check>>;
const DEADLINE: Duration = Duration::from_millis(2200);

pub(super) struct Collector {
    max_age: i64,
    slots: Semaphore,
}
svod_kernel::port!(Collector, "DiagnosticCollector");

pub(super) fn configure(platform: &mut Platform) -> Result<()> {
    let max_age = svod_kernel::config::str_var("SVOD_DATA_MAX_AGE_SECONDS")
        .map(|value| value.parse::<i64>())
        .transpose()
        .context("Invalid SVOD_DATA_MAX_AGE_SECONDS")?
        .unwrap_or(86400);
    ensure!(max_age > 0, "SVOD_DATA_MAX_AGE_SECONDS must be positive");
    platform.provide(Arc::new(Collector {
        max_age,
        slots: Semaphore::new(2),
    }));
    Ok(())
}

pub(super) fn wire(state: &AppState) {
    let Some(queue) = state.get::<dyn JobQueue>() else {
        return;
    };
    let weak = Arc::downgrade(state);
    queue.register(super::PROBE_JOB, Arc::new(move |_| {
        let weak = weak.clone();
        Box::pin(async move {
            let Some(state) = weak.upgrade() else { return Ok(()) };
            for (source, checks) in collect(&state).await? {
                for check in checks {
                    if matches!(check.status, Status::Down | Status::Degraded | Status::Quarantined | Status::Stale) {
                        tracing::warn!(%source, target = %check.target, status = ?check.status, "Operational check failed");
                    }
                }
            }
            Ok(())
        })
    }));
}

pub(super) async fn collect(state: &AppState) -> ApiResult<Checks> {
    let collector = state.require::<Collector>();
    let _slot = collector
        .slots
        .try_acquire()
        .map_err(|_| AppError::RateLimited(1))?;
    let enabled = state.get::<EnabledPlugins>().unwrap_or_default();
    let mut pending = Vec::new();
    for id in &enabled.0 {
        if let Some(probe) = state.get_named::<dyn Probe>(id) {
            pending.push(collect_one(id.clone(), probe, collector.max_age));
        }
    }
    if let Some(storage) = state.get::<Storage>()
        && let Some(pool) = storage.pool()
    {
        pending.push(collect_one(
            "postgres".into(),
            Arc::new(Postgres(pool.clone())),
            collector.max_age,
        ));
    }
    Ok(stream::iter(pending).buffer_unordered(5).collect().await)
}

async fn collect_one(id: String, probe: Arc<dyn Probe>, max_age: i64) -> (String, Vec<Check>) {
    let records = match timeout(DEADLINE, probe.check(max_age)).await {
        Ok(Ok(checks)) => checks,
        _ => vec![Check::new("probe", Status::Down)],
    };
    (id, records)
}

struct Postgres(PgPool);

#[async_trait::async_trait]
impl Probe for Postgres {
    async fn check(&self, _: i64) -> Result<Vec<Check>> {
        #[derive(QueryableByName)]
        struct Stats {
            #[diesel(sql_type = BigInt)]
            backends: i64,
            #[diesel(sql_type = BigInt)]
            blocked: i64,
            #[diesel(sql_type = BigInt)]
            deadlocks: i64,
            #[diesel(sql_type = BigInt)]
            commits: i64,
            #[diesel(sql_type = BigInt)]
            rollbacks: i64,
            #[diesel(sql_type = BigInt)]
            temp_bytes: i64,
        }
        let started = std::time::Instant::now();
        let mut db = self.0.get().await?;
        let wait = started.elapsed();
        let row: Stats = sql_query(
            "SELECT numbackends::bigint AS backends, deadlocks, xact_commit AS commits,
                xact_rollback AS rollbacks, temp_bytes,
                (SELECT count(*) FROM pg_locks WHERE database = datid AND NOT granted) AS blocked
             FROM pg_stat_database WHERE datname=current_database()",
        )
        .get_result(&mut *db)
        .await?;
        Ok(vec![
            Check::new("database", Status::Healthy)
                .measure("pool_wait_micros", wait.as_micros() as i64)
                .measure(
                    "query_micros",
                    (started.elapsed() - wait).as_micros() as i64,
                )
                .measure("connections", row.backends)
                .measure("waiting_locks", row.blocked)
                .measure("deadlocks", row.deadlocks)
                .measure("commits", row.commits)
                .measure("rollbacks", row.rollbacks)
                .measure("temp_bytes", row.temp_bytes),
        ])
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

pub(super) fn append_metrics(text: &mut String, groups: &Checks) {
    text.push_str("# TYPE svod_check_status gauge\n");
    for (source, checks) in groups {
        let source = escape(source);
        for check in checks {
            let target = escape(&check.target);
            let status = match check.status {
                Status::Healthy => "healthy",
                Status::Degraded => "degraded",
                Status::Down => "down",
                Status::Quarantined => "quarantined",
                Status::Stopped => "stopped",
                Status::Stale => "stale",
                Status::NotLoaded => "not_loaded",
                Status::Unknown => "unknown",
            };
            let _ = writeln!(
                text,
                "svod_check_status{{source=\"{source}\",target=\"{target}\",status=\"{status}\"}} 1"
            );
        }
    }
    text.push_str("# TYPE svod_check_value gauge\n");
    for (source, checks) in groups {
        let source = escape(source);
        for check in checks {
            let target = escape(&check.target);
            for (metric, value) in &check.metrics {
                let metric = escape(metric);
                let _ = writeln!(
                    text,
                    "svod_check_value{{source=\"{source}\",target=\"{target}\",metric=\"{metric}\"}} {value}"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freshness_respects_deadline_and_escapes_labels() {
        let checks = vec![
            Check::freshness("recent", 30, 30),
            Check::freshness("past\n\"", 31, 30),
            Check::freshness("future", -1, 30),
        ];
        assert_eq!(checks[0].status, Status::Healthy);
        assert_eq!(checks[2].status, Status::Unknown);
        let mut text = String::new();
        append_metrics(&mut text, &BTreeMap::from([("snapshot".into(), checks)]));
        assert!(text.contains(r#"target="past\n\"",status="stale"} 1"#));
    }
}
