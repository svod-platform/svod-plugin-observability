# svod-plugin-observability

Administrator-facing diagnostics and Prometheus exposition for an SVOD process and its shared dependencies.

## Features

- Runtime role, drain state, local telemetry and dependency diagnostics in one JSON response.
- Prometheus text-format metrics from kernel counters, gauges, histograms and registered operational probes.
- PostgreSQL pool statistics and database checks when PostgreSQL storage is configured.
- Optional background operational-check job through the job queue.
- Access restricted to authenticated users with the kernel `ADMIN` capability.

## Getting started

Add the static plugin to a product and configure authentication and role capabilities in that product:

```rust
use svod_kernel::plugin::Plugin;
use svod_plugin_observability::ObservabilityPlugin;

fn plugins() -> Vec<Box<dyn Plugin>> {
    vec![Box::new(ObservabilityPlugin)]
}
```

Visit the administrator endpoints under the host's `/api/v1` prefix:

| Endpoint | Output |
| --- | --- |
| `GET /api/v1/observability/diagnostics` | JSON runtime details, metrics snapshot and dependency checks. |
| `GET /api/v1/observability/metrics` | Prometheus text exposition. |

The plugin does not start a Prometheus server or configure external alert rules. See the [operations guide](docs/guide.md) for endpoint access, metric labels, custom probes and background checks.

## Build from source

SVOD crates currently use sibling-directory Cargo path dependencies. Check out compatible source revisions together rather than assuming these modules are distributed as registry packages. This crate uses kernel 0.4.x and Rust edition 2024. The kernel uses svod-tracing 0.1.x.

Install a current stable Rust toolchain (including rustfmt and Clippy), and the native PostgreSQL development library if required by the kernel dependencies. For Debian or Ubuntu: `sudo apt-get install libpq-dev`.

From a new development directory:

```sh
git clone https://github.com/svod-platform/svod-tracing.git
git clone https://github.com/svod-platform/svod-kernel.git
git clone https://github.com/svod-platform/svod-plugin-observability.git
cd svod-plugin-observability
cargo test --all
```

For a product checked out as a sibling directory, add these entries to its `Cargo.toml`:

```toml
[dependencies]
svod-kernel = { version = "0.4", path = "../svod-kernel" }
svod-plugin-observability = { version = "0.1", path = "../svod-plugin-observability" }
```

For development, also run `cargo fmt --all -- --check` and `cargo clippy --all-targets --all-features -- -D warnings`.

See the [SVOD platform overview](https://github.com/svod-platform) for the architecture and complete module list.

See the [SVOD workspace setup and dependency map](https://github.com/svod-platform/.github/blob/main/docs/workspace.md) for the full source checkout.

## License

Licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution.

Applications built on SVOD may optionally include the attribution **Powered by SVOD**.
