//! Administrator diagnostics for the current process and its shared dependencies.
mod probes;
use axum::{Json, Router, extract::State, http::header, response::IntoResponse, routing::get};
use serde::Serialize;
use svod_kernel::{
    AppState,
    authz::caps::ADMIN,
    domain::access::AuthUser,
    error::{ApiResult, AppError},
    platform::{Platform, Port},
    plugin::{Plugin, PluginManifest},
    runtime,
    session::CurrentUser,
    storage::Storage,
    telemetry,
};
use utoipa::{OpenApi, ToSchema};

pub const PROBE_JOB: &str = "observability.check";

pub struct ObservabilityPlugin;

#[async_trait::async_trait]
impl Plugin for ObservabilityPlugin {
    async fn provide_ports(&self, platform: &mut Platform) -> anyhow::Result<()> {
        probes::configure(platform)
    }

    fn wire(&self, state: &AppState) {
        probes::wire(state);
    }
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: "observability",
            name: "Observability",
            version: env!("CARGO_PKG_VERSION"),
            kernel: "0.4",
            deps: &[],
            default_enabled: true,
            requires: &[],
            provides: &[probes::Collector::NAME],
            features: &["diagnostics", "prometheus"],
        }
    }

    fn routes(&self) -> Router<AppState> {
        Router::new()
            .route("/observability/diagnostics", get(diagnostics))
            .route("/observability/metrics", get(metrics))
    }

    fn openapi(&self) -> Option<utoipa::openapi::OpenApi> {
        Some(Api::openapi())
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(diagnostics, metrics),
    components(schemas(
        Diagnostics,
        DiagnosticsMode,
        svod_kernel::diagnostics::Check,
        svod_kernel::diagnostics::Status,
        telemetry::Snapshot,
        telemetry::Series,
        telemetry::Metric
    ))
)]
struct Api;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum DiagnosticsMode {
    All,
    Api,
    Worker,
    Scheduler,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct Diagnostics {
    mode: DiagnosticsMode,
    draining: bool,
    workers_enabled: bool,
    scheduling_enabled: bool,
    metrics: telemetry::Snapshot,
    checks: std::collections::BTreeMap<String, Vec<svod_kernel::diagnostics::Check>>,
}

fn authorize(user: &AuthUser) -> ApiResult<()> {
    if user.is_guest() || user.uid().is_empty() {
        return Err(AppError::Unauthorized);
    }
    if !user.can(ADMIN) {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

fn snapshot(state: &AppState) -> telemetry::Snapshot {
    if let Some(storage) = state.get::<Storage>()
        && let Some(pool) = storage.pool()
    {
        let status = pool.status();
        telemetry::gauge("postgres_pool", "capacity", status.max_size as i64);
        telemetry::gauge("postgres_pool", "size", status.size as i64);
        telemetry::gauge("postgres_pool", "available", status.available as i64);
        telemetry::gauge("postgres_pool", "waiting", status.waiting as i64);
    }
    telemetry::gauge("runtime", "draining", i64::from(runtime::draining()));
    telemetry::snapshot()
}

#[utoipa::path(get, path = "/api/v1/observability/diagnostics", tag = "Observability",
    operation_id = "readDiagnostics",
    responses((status = 200, body = Diagnostics), (status = 401), (status = 403), (status = 429)))]
async fn diagnostics(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<impl IntoResponse> {
    authorize(&user)?;
    let mode = match runtime::mode() {
        runtime::Mode::All => DiagnosticsMode::All,
        runtime::Mode::Api => DiagnosticsMode::Api,
        runtime::Mode::Worker => DiagnosticsMode::Worker,
        runtime::Mode::Scheduler => DiagnosticsMode::Scheduler,
    };
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(Diagnostics {
            mode,
            draining: runtime::draining(),
            workers_enabled: runtime::workers_enabled(),
            scheduling_enabled: runtime::scheduling_enabled(),
            checks: probes::collect(&state).await?,
            metrics: snapshot(&state),
        }),
    ))
}

#[utoipa::path(get, path = "/api/v1/observability/metrics", tag = "Observability",
    operation_id = "scrapeMetrics",
    responses((status = 200, body = String, content_type = "text/plain"), (status = 401), (status = 403), (status = 429)))]
async fn metrics(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<impl IntoResponse> {
    authorize(&user)?;
    let checks = probes::collect(&state).await?;
    let mut body = snapshot(&state).prometheus();
    probes::append_metrics(&mut body, &checks);
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        body,
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use svod_kernel::{
        authz::{RoleDef, RoleModel},
        domain::access::Role,
    };

    #[test]
    fn diagnostics_require_admin_capability_and_identity() {
        let model = Arc::new(RoleModel {
            roles: vec![RoleDef {
                id: "operator",
                label_ru: "Operator",
                label_en: "Operator",
                clearance: 1,
                caps: &[ADMIN],
            }],
            anonymous: "guest",
            default: "member",
        });
        let mut user = AuthUser::guest(Some(model));
        assert!(matches!(authorize(&user), Err(AppError::Unauthorized)));
        user.uid = "uid".into();
        user.role = Role::new("admin");
        assert!(matches!(authorize(&user), Err(AppError::Forbidden)));
        user.role = Role::new("operator");
        assert!(authorize(&user).is_ok());
    }
}
