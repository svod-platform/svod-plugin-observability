# Operations and extension guide

## Configuration and access

| Environment variable | Default | Meaning |
| --- | ---: | --- |
| `SVOD_DATA_MAX_AGE_SECONDS` | 86400 | Positive integer passed to operational probes as a default acceptable data age. Individual probes decide whether and how to use it. |

No dedicated database or metric collector is required. PostgreSQL diagnostics are added if the kernel's `Storage` port contains a pool; plugin-specific diagnostics are discovered by matching each enabled plugin ID to a named kernel `Probe`.

The diagnostics and metrics endpoints require a non-guest authenticated user with a nonempty UID and the kernel `ADMIN` capability. A role called `admin` is not sufficient unless the product's role model grants that capability. An authorized monitoring identity must be configured using the host/product's authentication mechanism; never expose or make an unauthenticated public exception to the metrics route without a deliberate security decision.

Both responses use `Cache-Control: private, no-store`. Unauthorized requests return 401; authenticated identities without the capability receive 403. Only two diagnostics collections can be active per process; additional concurrent collections return 429 (retry after one second). Up to five probes are evaluated concurrently, with a 2.2-second per-probe deadline, not a global deadline. Failed or timed-out probes are reported as `down` without forwarding raw exception details.

## Diagnostics

The JSON response exposes these top-level fields:

| Field | Meaning |
| --- | --- |
| `mode` | `all`, `api`, `worker`, or `scheduler`. |
| `draining` | Whether this process has started draining. |
| `workersEnabled` | Whether the current runtime mode permits workers. |
| `schedulingEnabled` | Whether the current mode permits scheduled work. |
| `metrics` | Current process telemetry snapshot. |
| `checks` | Map of source (plugin ID or `postgres`) to operational check arrays. |

Check records contain a stable `target`, `status` and numeric `metrics`. Possible statuses are `healthy`, `degraded`, `down`, `quarantined`, `stopped`, `stale`, `not_loaded` and `unknown`. Absence of a check does not establish health.

The PostgreSQL probe reports pool checkout wait and query duration (microseconds), connections, waiting locks, deadlocks, commits, rollbacks and temporary bytes from the current database. Pool capacity, size, available and waiting values are also recorded as process gauges. These are operational observations; the collector does not perform repair or migration.

## Prometheus

Use `GET /api/v1/observability/metrics` with a configured administrative identity. The endpoint returns `text/plain; version=0.0.4; charset=utf-8`. Configure Prometheus to scrape authorized application instances and use the exact host authentication scheme (which depends on your product). Avoid logging authorization headers.

| Metric family | Description |
| --- | --- |
| `svod_operation_errors_total` | Kernel operation errors. |
| `svod_operation_duration_seconds` | Kernel operation duration histogram. |
| `svod_operation_value_total` | Application-instrumented counters. |
| `svod_operation_gauge` | Application-instrumented gauges. |
| `svod_check_status` | Gauge with `source`, `target`, and current `status` labels, value 1 for the emitted status. |
| `svod_check_value` | Gauge with `source`, `target` and `metric` labels. |

For example, `svod_check_status{source="postgres",target="database",status="healthy"}` identifies the emitted healthy check. Monitor explicit down/degraded states, latency and availability, and handle missing series separately; the plugin exports process-local telemetry, not a globally aggregated history.

## Add an operational probe

A static consumer plugin can implement the kernel `Probe` trait and register it by its own manifest ID during `provide_ports`. The collector only looks up enabled IDs.

```rust
use std::sync::Arc;
use svod_kernel::{diagnostics::{Check, Probe, Status}, platform::Platform};

struct ExampleProbe;

#[async_trait::async_trait]
impl Probe for ExampleProbe {
    async fn check(&self, _max_age_seconds: i64) -> anyhow::Result<Vec<Check>> {
        // Read a bounded service status; replace this example with a real observation.
        Ok(vec![Check::new("example", Status::Unknown)])
    }
}

fn provide_probe(platform: &mut Platform) -> anyhow::Result<()> {
    platform.provide_named::<dyn Probe>("example-plugin", Arc::new(ExampleProbe))
}
```

Use stable target and metric names, and never include raw errors, credentials, user IDs or arbitrary payloads in probe output. Use `Check::freshness(target, age, max_age)` for data that can become stale; negative ages produce unknown. Probe code should be read-only and bounded. For custom application telemetry use the kernel `telemetry::observe`, `count` and `gauge` APIs with stable low-cardinality names.

## Periodic checks

When a `JobQueue` is available, the plugin registers the ordinary job kind `observability.check` (exported as `PROBE_JOB`). It does not enqueue or schedule itself. Register a schedule using [svod-plugin-scheduler](https://github.com/svod-platform/svod-plugin-scheduler) if needed. The handler logs operational warnings for down, degraded, quarantined or stale checks. It is not a durable metrics storage or alerting service.

## Tests

Run `cargo test --all` from the plugin checkout. Unit tests cover capability-based endpoint authorization and check freshness and metric-label escaping. A real PostgreSQL service, authorized HTTP client and registered probes are needed to verify deployment-specific scrape behavior.

Source: [plugin and endpoint handlers](../src/lib.rs), [collector and probes](../src/probes.rs); kernel [diagnostic contracts](https://github.com/svod-platform/svod-kernel/blob/main/src/diagnostics.rs) and [telemetry](https://github.com/svod-platform/svod-kernel/blob/main/src/telemetry.rs).
