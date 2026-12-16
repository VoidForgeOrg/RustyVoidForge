//! Tracing and OTLP setup: the one telemetry initialization every binary calls (Technical Plan
//! P0.6, decision log D-016).
//!
//! `init` installs a global `tracing` subscriber that writes INFO and above to stderr. When
//! `OTEL_EXPORTER_OTLP_ENDPOINT` is set (for the local stack, `http://localhost:4318`), spans are
//! also exported over OTLP/HTTP to `<endpoint>/v1/traces`, and metrics recorded through [`meter`]
//! to `<endpoint>/v1/metrics` every 10 s (P5.1, D-064). Without it, the binary still runs and
//! logs locally, metrics are no-ops, and nothing waits on a collector. Export never blocks the
//! caller: spans queue in a bounded batch, and both exporters run on their own threads.
//!
//! [`traceparent`] and [`set_remote_parent`] carry a trace across HTTP: the web and the bots send
//! the header, and the API joins the caller's trace from it, reading nothing else.
//!
//! Call [`Telemetry::shutdown`] before the process exits: it flushes buffered spans and reports
//! spans that could not be delivered, instead of dropping them silently.
//!
//! Every exported span and metric carries the binary's [`Version`] on its resource (Decision 9,
//! D-076): `service.version` is the release when [`RELEASE_VAR`] is set, else the build, beside
//! `voidforge.build`, `voidforge.commit` and, when set, `voidforge.release`.
//!
//! P7.3 (D-078) adds:
//! - **logs over OTLP** to `<endpoint>/v1/logs`: exactly the events stderr shows (the same filter,
//!   [`Quieting`]), each with the trace and span ID of the span it is logged in, on the same
//!   resource. Nothing from the exporters' own crates is exported, and stderr is unchanged;
//! - **`service.instance.id`**: one fresh UUID per process on every signal's resource (G1.1);
//! - **G0.1**: a rate-limited WARN when a signal's export fails, and an INFO when it recovers
//!   (`watch`);
//! - [`Telemetry::flush_for_exit`], for a process that exits with `std::process::exit`.

use std::collections::HashMap;
use std::time::Duration;

use opentelemetry::propagation::{Extractor, TextMapPropagator as _};
use opentelemetry::trace::{TraceContextExt as _, TracerProvider as _};
use opentelemetry_otlp::WithExportConfig as _;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_opentelemetry::OpenTelemetrySpanExt as _;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Layer as _, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;

pub mod peak;
pub mod tally;
mod version;
mod watch;
pub use version::{
    BUILD, BUILD_DISPLAY, BuildInfo, InvalidRelease, MAX_RELEASE_LEN, RELEASE_VAR, Version,
};

/// The resource key for the build (`main.482`, or `local`).
pub const BUILD_KEY: &str = "voidforge.build";
/// The resource key for the full commit (or `unknown`).
pub const COMMIT_KEY: &str = "voidforge.commit";
/// The resource key for the release, present only when one is set.
pub const RELEASE_KEY: &str = "voidforge.release";
/// The resource key for this process (G1.1, D-078): one fresh UUID per process.
pub const INSTANCE_KEY: &str = "service.instance.id";

/// The standard OpenTelemetry variable naming the OTLP base URL; `/v1/traces` is appended.
pub const ENDPOINT_VAR: &str = "OTEL_EXPORTER_OTLP_ENDPOINT";

/// How long one export may take before it counts as failed.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(5);

/// Why telemetry could not start or could not deliver its spans.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The OTLP exporter could not be built for the configured endpoint.
    #[error("cannot build the OTLP exporter for {endpoint}: {source}")]
    Exporter {
        /// The traces URL the exporter was built for.
        endpoint: String,
        /// The exporter's own error.
        source: opentelemetry_otlp::ExporterBuildError,
    },
    /// `VOIDFORGE_RELEASE` holds something a release can't be: a usage error, so binaries exit 2.
    #[error(transparent)]
    Release(#[from] InvalidRelease),
    /// A global `tracing` subscriber is already installed in this process.
    #[error("telemetry is already initialized in this process: {0}")]
    AlreadyInitialized(#[from] tracing_subscriber::util::TryInitError),
    /// Buffered spans could not be delivered when flushing or shutting down.
    #[error("spans could not be delivered to {endpoint}: {source}")]
    Delivery {
        /// The traces URL spans were sent to.
        endpoint: String,
        /// The SDK's error.
        source: opentelemetry_sdk::error::OTelSdkError,
    },
}

/// Keeps the exporters alive; [`Telemetry::shutdown`] flushes them. Dropping it without calling
/// `shutdown` still flushes, and reports a failure on stderr.
#[derive(Debug)]
#[must_use = "call Telemetry::shutdown before exit, or buffered spans may be lost"]
pub struct Telemetry {
    exporter: Option<Exporter>,
    version: Version,
}

#[derive(Debug)]
struct Exporter {
    endpoint: String,
    provider: SdkTracerProvider,
    meters: SdkMeterProvider,
    logs: SdkLoggerProvider,
    /// Each signal's export results (G0.1).
    watches: Vec<std::sync::Arc<watch::Watch>>,
    /// `voidforge.process.start_time`, observed at every export (P7.6a, D-081).
    _started: metrics::ObservableGauge<f64>,
    _process: process::ProcessMetrics,
}

/// The metric naming when this process started, in Unix seconds: constant for the process, and
/// exported every [`METRICS_EVERY`] with its `instance`. A dashboard counting from a series'
/// birth needs it to tell a new process from a gap in Prometheus (P7.6a QA's F1, D-081).
pub const START_TIME_METRIC: &str = "voidforge.process.start_time";

/// This process's start, as [`START_TIME_METRIC`] reports it: when telemetry was first built.
fn started_unix_s() -> f64 {
    static STARTED: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *STARTED.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    })
}

/// Initializes telemetry for the binary named `service_name`, which becomes the OpenTelemetry
/// `service.name`. Reads [`ENDPOINT_VAR`] to decide whether spans and metrics are exported, and
/// [`RELEASE_VAR`] for the release ([`Telemetry::version`]).
///
/// # Errors
/// [`Error::Release`] for an invalid release, before anything is installed; the others as named.
pub fn init(service_name: &'static str) -> Result<Telemetry, Error> {
    init_quieting(service_name, &[])
}

/// [`init`], dropping the events `quiet` names (P5.1 T4, D-064: a library's error that the binary
/// already reports in its own words). Every other event, at every level, still passes.
pub fn init_quieting(
    service_name: &'static str,
    quiet: &'static [Quiet],
) -> Result<Telemetry, Error> {
    let endpoint = std::env::var(ENDPOINT_VAR)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let version = Version::from_env(service_name)?;
    let (subscriber, telemetry) = build(version, endpoint.as_deref(), quiet)?;
    subscriber.try_init()?;
    if let Some(exporter) = &telemetry.exporter {
        opentelemetry::global::set_meter_provider(exporter.meters.clone());
    }
    Ok(telemetry)
}

impl Telemetry {
    /// The binary's identity, as its resource carries it (and `/version` reports it).
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// Whether spans and metrics are exported over OTLP (an endpoint was configured).
    pub fn exports(&self) -> bool {
        self.exporter.is_some()
    }

    /// Flushes buffered spans and metrics and stops the exporters. Fails if they could not be
    /// delivered.
    pub fn shutdown(mut self) -> Result<(), Error> {
        match self.exporter.take() {
            Some(exporter) => exporter.shutdown(),
            None => Ok(()),
        }
    }
}

impl Drop for Telemetry {
    fn drop(&mut self) {
        if let Some(exporter) = self.exporter.take()
            && let Err(error) = exporter.shutdown()
        {
            eprintln!("voidforge-telemetry: {error}");
        }
    }
}

impl Exporter {
    /// Flushes the spans (a flush, unlike a shutdown, reports a rejected export), then always
    /// shuts the span exporter down, even when the flush failed: the global subscriber still holds
    /// it, so skipping shutdown would leave it running. Beside that, the metrics' shutdown exports
    /// what they hold. Side by side, and with a short shutdown after a failed flush, a collector
    /// that doesn't answer costs about one export timeout, not four (P5.1 M7). A span failure is
    /// reported first.
    fn shutdown(self) -> Result<(), Error> {
        for line in self
            .watches
            .iter()
            .filter_map(|w| w.pending(std::time::Instant::now()))
        {
            line.emit();
        }
        let (spans, metrics, logs) = std::thread::scope(|scope| {
            let metrics = scope.spawn(|| self.meters.shutdown());
            let logs = scope.spawn(|| self.logs.shutdown());
            let spans = match self.provider.force_flush() {
                Ok(()) => self.provider.shutdown(),
                Err(e) => {
                    let _ = self.provider.shutdown_with_timeout(AFTER_A_FAILED_FLUSH);
                    Err(e)
                }
            };
            (spans, metrics.join(), logs.join())
        });
        let panicked = |what: &str| {
            Err(opentelemetry_sdk::error::OTelSdkError::InternalFailure(
                format!("the {what} shutdown panicked"),
            ))
        };
        let metrics = metrics.unwrap_or_else(|_| panicked("metrics"));
        let logs = logs.unwrap_or_else(|_| panicked("logs"));
        spans
            .and(metrics)
            .and(logs)
            .map_err(|source| Error::Delivery {
                endpoint: self.endpoint,
                source,
            })
    }
}

/// A flush for the process's exit, started by [`Telemetry::flush_for_exit`].
#[derive(Debug)]
#[must_use = "wait for the flush, or it may not finish before the exit"]
pub struct Flushing {
    results: std::sync::mpsc::Receiver<Result<(), opentelemetry_sdk::error::OTelSdkError>>,
    pending: usize,
    endpoint: Option<String>,
}

/// How a [`Flushing`] ended.
#[derive(Debug)]
pub enum Flushed {
    /// Everything buffered was delivered (or nothing is exported).
    Delivered,
    /// A signal's flush failed.
    Failed(Error),
    /// The time ran out with a flush still running.
    TimedOut,
}

impl Flushing {
    /// Waits until every signal's flush has ended or `deadline` passes, whichever is first. The
    /// flush threads aren't joined: on a timeout they keep running until the process exits, which
    /// is what bounds the exit.
    pub fn wait_until(self, deadline: std::time::Instant) -> Flushed {
        let mut failure = None;
        for _ in 0..self.pending {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.results.recv_timeout(left) {
                Ok(Ok(())) => {}
                Ok(Err(source)) => {
                    failure.get_or_insert(source);
                }
                Err(_) => return Flushed::TimedOut,
            }
        }
        match failure {
            None => Flushed::Delivered,
            Some(source) => Flushed::Failed(Error::Delivery {
                endpoint: self.endpoint.unwrap_or_default(),
                source,
            }),
        }
    }
}

impl Telemetry {
    /// Starts flushing every buffered span, metric and log record, each signal on its own thread,
    /// for a process that is about to exit with [`std::process::exit`] (P7.3, D-078: `serve`'s
    /// every exit). Nothing is shut down: the exit ends the exporters, so no drop can block it.
    /// Against a healthy collector this delivers what [`Telemetry::shutdown`] does.
    pub fn flush_for_exit(&self) -> Flushing {
        let (sender, results) = std::sync::mpsc::channel();
        let Some(exporter) = &self.exporter else {
            return Flushing {
                results,
                pending: 0,
                endpoint: None,
            };
        };
        // What G0.1's rate limit held back goes out first, so the flush carries it.
        for line in exporter
            .watches
            .iter()
            .filter_map(|w| w.pending(std::time::Instant::now()))
        {
            line.emit();
        }
        let spans = exporter.provider.clone();
        let meters = exporter.meters.clone();
        let logs = exporter.logs.clone();
        let watches = exporter.watches.clone();
        let pending = 1;
        std::thread::spawn(move || {
            let result = std::thread::scope(|scope| {
                let spans = scope.spawn(|| spans.force_flush());
                let meters = scope.spawn(|| meters.force_flush());
                let first = logs.force_flush();
                let joined = |handle: std::thread::ScopedJoinHandle<'_, _>| {
                    handle.join().unwrap_or_else(|_| {
                        Err(opentelemetry_sdk::error::OTelSdkError::InternalFailure(
                            "a flush panicked".to_owned(),
                        ))
                    })
                };
                let (spans, meters) = (joined(spans), joined(meters));
                // What this flush itself showed (an outage's first success, or a failure), logged
                // now and carried by one more logs flush (G0.1: a recovery is never dropped).
                let mut again = false;
                for line in watches
                    .iter()
                    .filter_map(|w| w.pending(std::time::Instant::now()))
                {
                    line.emit();
                    again = true;
                }
                let second = if again { logs.force_flush() } else { Ok(()) };
                spans.and(meters).and(first).and(second)
            });
            let _ = sender.send(result);
        });
        Flushing {
            results,
            pending,
            endpoint: Some(exporter.endpoint.clone()),
        }
    }
}

/// The span exporter's shutdown after its flush already failed: it only has to stop.
const AFTER_A_FAILED_FLUSH: Duration = Duration::from_secs(1);

/// The OpenTelemetry trace ID of `span`, as 32 hex digits, when spans are exported.
pub fn trace_id(span: &tracing::Span) -> Option<String> {
    let context = span.context();
    let span_context = context.span().span_context().clone();
    span_context
        .is_valid()
        .then(|| span_context.trace_id().to_string())
}

/// The W3C `traceparent` header naming `span`, for an outgoing request (P5.1, D-064), when spans
/// are exported. Our own requests carry no `tracestate` or baggage.
pub fn traceparent(span: &tracing::Span) -> Option<String> {
    let mut headers = HashMap::new();
    TraceContextPropagator::new().inject_context(&span.context(), &mut headers);
    headers.remove(TRACEPARENT)
}

/// Makes the remote span an incoming request's `traceparent` names the parent of `span`, so the
/// request joins the caller's trace. Only `traceparent` is read: an outside caller can choose
/// which trace a request joins and nothing else, never `tracestate` or baggage (P5.1 T3). A
/// missing or malformed header leaves `span` a root.
pub fn set_remote_parent(span: &tracing::Span, traceparent: Option<&str>) {
    let Some(value) = traceparent else {
        return;
    };
    let context = TraceContextPropagator::new().extract(&OnlyTraceparent(value));
    if context.span().span_context().is_valid() {
        // Fails only when the span isn't exported (no OpenTelemetry layer): nothing to join.
        let _ = span.set_parent(context);
    }
}

/// Links `span` to `to`'s span, when both are exported: the host's turn names the commands it
/// carried, each in its own trace.
pub fn link(span: &tracing::Span, to: &tracing::Span) {
    let target = to.context().span().span_context().clone();
    if target.is_valid() {
        span.add_link(target);
    }
}

const TRACEPARENT: &str = "traceparent";

/// The one header the API trusts from outside.
struct OnlyTraceparent<'a>(&'a str);

impl Extractor for OnlyTraceparent<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        (key == TRACEPARENT).then_some(self.0)
    }

    fn keys(&self) -> Vec<&str> {
        vec![TRACEPARENT]
    }
}

/// An event to drop: from a target starting with `target`, at `level`, with a field whose text
/// contains `contains`.
#[derive(Debug)]
pub struct Quiet {
    /// The event's target prefix, for example `tower_sessions_core`.
    pub target: &'static str,
    /// The event's level.
    pub level: tracing::Level,
    /// Text one of the event's fields contains.
    pub contains: &'static str,
}

/// INFO and above, minus sqlx's own events ([`sqlx_kept`]) and the events [`Quiet`] names: the
/// filter [`init_quieting`] puts on every layer, public so a test can put it on its own.
#[derive(Debug, Clone, Copy)]
pub struct Quieting(&'static [Quiet]);

impl Quieting {
    /// The filter for `quiet`.
    #[must_use]
    pub fn new(quiet: &'static [Quiet]) -> Self {
        Self(quiet)
    }
}

impl<S> tracing_subscriber::layer::Filter<S> for Quieting {
    fn enabled(
        &self,
        meta: &tracing::Metadata<'_>,
        _: &tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        *meta.level() <= tracing::Level::INFO && sqlx_kept(meta)
    }

    fn event_enabled(
        &self,
        event: &tracing::Event<'_>,
        _: &tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        let meta = event.metadata();
        let named = |q: &&Quiet| *meta.level() == q.level && meta.target().starts_with(q.target);
        if !self.0.iter().any(|q| named(&q)) {
            return true;
        }
        let mut text = FieldText(String::new());
        event.record(&mut text);
        !self
            .0
            .iter()
            .any(|q| named(&q) && text.0.contains(q.contains))
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::INFO)
    }
}

/// Whether an event from sqlx passes (P7.6c, D-083, which lists every INFO and WARN event sqlx
/// 0.9 can emit and why each goes). sqlx's events carry its own error `Display`, which D-079's
/// `Checked` keeps out of our lines, and its slow-statement and slow-acquire lines repeat P7.4's;
/// what they'd say reaches the operator through our own lines. Two are kept, because nothing of
/// ours says them:
/// - `sqlx_core::pool::connection` at WARN: a connection that failed its check on release and was
///   dropped (it runs after our call returns, so no line of ours sees it);
/// - `sqlx::postgres::notice` at WARN and above: a server WARNING about one of our statements.
///
/// Every other target is anyone else's, and passes.
#[must_use]
pub fn sqlx_kept(meta: &tracing::Metadata<'_>) -> bool {
    let target = meta.target();
    let crate_name = target.split("::").next().unwrap_or(target);
    if crate_name != "sqlx" && !crate_name.starts_with("sqlx_") {
        return true;
    }
    let level = *meta.level();
    (target.starts_with("sqlx_core::pool::connection") && level == tracing::Level::WARN)
        || (target == "sqlx::postgres::notice" && level <= tracing::Level::WARN)
}

/// Every field of an event, as text.
struct FieldText(String);

impl tracing::field::Visit for FieldText {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push_str(field.name());
        self.0.push('=');
        self.0.push_str(value);
        self.0.push(' ');
    }
}

/// The OTLP logs' filter: stderr's ([`Quieting`]), minus the exporters' own crates, so exporting
/// never logs about itself into its own queue (R2-4, D-078). At INFO they log nothing today; this
/// keeps it that way.
#[derive(Debug, Clone, Copy)]
struct ForOtlpLogs(Quieting);

/// Targets the OTLP logs never carry: the telemetry pipeline and its HTTP client.
fn exporter_internal(target: &str) -> bool {
    let crate_name = target.split("::").next().unwrap_or(target);
    crate_name.starts_with("opentelemetry")
        || matches!(
            crate_name,
            "tracing_opentelemetry" | "hyper" | "hyper_util" | "h2" | "reqwest"
        )
}

impl<S> tracing_subscriber::layer::Filter<S> for ForOtlpLogs {
    fn enabled(
        &self,
        meta: &tracing::Metadata<'_>,
        cx: &tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        !exporter_internal(meta.target()) && self.0.enabled(meta, cx)
    }

    fn event_enabled(
        &self,
        event: &tracing::Event<'_>,
        cx: &tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        self.0.event_enabled(event, cx)
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::INFO)
    }
}

/// Builds the subscriber without installing it, so tests can scope it to one thread.
fn build(
    version: Version,
    endpoint: Option<&str>,
    quiet: &'static [Quiet],
) -> Result<(impl tracing::Subscriber + Send + Sync, Telemetry), Error> {
    let service_name = version.service;
    let exporter = endpoint.map(|base| exporter(&version, base)).transpose()?;
    let otel_layer = exporter.as_ref().map(|exporter| {
        span_layer(exporter.provider.tracer(service_name)).with_filter(Quieting(quiet))
    });
    let logs_layer = exporter.as_ref().map(|exporter| {
        opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge::new(&exporter.logs)
            .with_filter(ForOtlpLogs(Quieting(quiet)))
    });
    let subscriber = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(Quieting(quiet)),
        )
        .with(otel_layer)
        .with(logs_layer);
    Ok((subscriber, Telemetry { exporter, version }))
}

/// The OpenTelemetry layer every exporting subscriber uses, the tests' capture included. It
/// records no `code.*` location attributes: a dependency's span would carry the build host's
/// absolute path, the user's home directory in it (QA's N1 on P5.1).
fn span_layer<S>(
    tracer: opentelemetry_sdk::trace::SdkTracer,
) -> tracing_opentelemetry::OpenTelemetryLayer<S, opentelemetry_sdk::trace::SdkTracer>
where
    S: tracing::Subscriber + for<'span> tracing_subscriber::registry::LookupSpan<'span>,
{
    tracing_opentelemetry::layer()
        .with_tracer(tracer)
        .with_location(false)
}

/// How often metrics are sent while the process runs.
const METRICS_EVERY: Duration = Duration::from_secs(10);

/// The resource every span and metric carries: the SDK's defaults (its `telemetry.sdk.*` and
/// `OTEL_RESOURCE_ATTRIBUTES`), then `service.name`, `service.version` and the build's keys, which
/// win over the same keys from the environment.
fn resource(version: &Version) -> Resource {
    let mut attributes = vec![
        KeyValue::new(INSTANCE_KEY, instance_id().to_owned()),
        KeyValue::new("service.version", version.service_version().to_owned()),
        KeyValue::new(BUILD_KEY, version.build.build),
        KeyValue::new(COMMIT_KEY, version.build.commit),
    ];
    if let Some(release) = &version.release {
        attributes.push(KeyValue::new(RELEASE_KEY, release.clone()));
    }
    Resource::builder()
        .with_service_name(version.service)
        .with_attributes(attributes)
        .build()
}

/// This process's `service.instance.id`: a fresh UUID (v7), the same on every signal and every
/// provider of the process (G1.1, D-078). It names a start, nothing else.
pub fn instance_id() -> &'static str {
    static INSTANCE: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| uuid::Uuid::now_v7().to_string());
    &INSTANCE
}

fn exporter(version: &Version, base: &str) -> Result<Exporter, Error> {
    let base = base.trim_end_matches('/');
    let endpoint = format!("{base}/v1/traces");
    let span_exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_endpoint(endpoint.clone())
        .with_timeout(EXPORT_TIMEOUT)
        .build()
        .map_err(|source| Error::Exporter {
            endpoint: endpoint.clone(),
            source,
        })?;
    let metrics_endpoint = format!("{base}/v1/metrics");
    let metric_exporter = opentelemetry_otlp::MetricExporter::builder()
        .with_http()
        .with_endpoint(metrics_endpoint.clone())
        .with_timeout(EXPORT_TIMEOUT)
        .build()
        .map_err(|source| Error::Exporter {
            endpoint: metrics_endpoint,
            source,
        })?;
    let logs_endpoint = format!("{base}/v1/logs");
    let log_exporter = opentelemetry_otlp::LogExporter::builder()
        .with_http()
        .with_endpoint(logs_endpoint.clone())
        .with_timeout(EXPORT_TIMEOUT)
        .build()
        .map_err(|source| Error::Exporter {
            endpoint: logs_endpoint,
            source,
        })?;
    let report = watch::reporter();
    let watches =
        ["traces", "metrics", "logs"].map(|signal| watch::Watch::new(signal, report.clone()));
    let resource = resource(version);
    let provider = SdkTracerProvider::builder()
        .with_resource(resource.clone())
        .with_batch_exporter(watch::Watched::new(span_exporter, watches[0].clone()))
        .build();
    let meters = SdkMeterProvider::builder()
        .with_resource(resource.clone())
        .with_reader(
            PeriodicReader::builder(watch::Watched::new(metric_exporter, watches[1].clone()))
                .with_interval(METRICS_EVERY)
                .build(),
        )
        .build();
    let started = started_unix_s();
    let _started = metrics::MeterProvider::meter(&meters, "voidforge-telemetry")
        .f64_observable_gauge(START_TIME_METRIC)
        .with_unit("s")
        .with_description("When this process started, in Unix seconds")
        .with_callback(move |gauge| gauge.observe(started, &[]))
        .build();
    // Process CPU and its cgroup's throttling, where Linux's files say (P7.6b, G3.2).
    let _process = process::register(&metrics::MeterProvider::meter(
        &meters,
        "voidforge-telemetry",
    ));
    // The SDK's batch defaults: a queue of 2,048 that drops when full, so recording never waits.
    let logs = SdkLoggerProvider::builder()
        .with_resource(resource)
        .with_batch_exporter(watch::Watched::new(log_exporter, watches[2].clone()))
        .build();
    Ok(Exporter {
        endpoint,
        provider,
        meters,
        logs,
        watches: watches.into(),
        _started,
        _process,
    })
}

/// The instruments' types, for the crates that record metrics.
pub use opentelemetry::KeyValue;
pub use opentelemetry::metrics;

/// The meter a crate records its metrics with; a no-op when nothing is exported.
pub fn meter(name: &'static str) -> metrics::Meter {
    opentelemetry::global::meter(name)
}

#[cfg(feature = "testing")]
pub mod testing;

#[cfg(feature = "http")]
pub mod http;
mod process;

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    use super::*;

    /// A received HTTP request: request line, lower-cased headers and body bytes.
    struct Request {
        line: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Request {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        }
    }

    /// An OTLP/HTTP collector on a free local port that answers every request with `status`
    /// (for example "200 OK") and hands each request to the test.
    fn collector(status: &'static str) -> (String, mpsc::Receiver<Request>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let base = format!("http://{}", listener.local_addr().expect("local address"));
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.expect("accept the exporter's connection");
                let request = read_request(&stream);
                let response =
                    format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                (&stream)
                    .write_all(response.as_bytes())
                    .expect("answer the exporter");
                if sender.send(request).is_err() {
                    break; // the test has finished
                }
            }
        });
        (base, receiver)
    }

    fn read_request(stream: &TcpStream) -> Request {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).expect("request line");
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).expect("header line");
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            let (key, value) = header.split_once(':').expect("header has a colon");
            headers.push((key.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
        let length: usize = headers
            .iter()
            .find(|(key, _)| key == "content-length")
            .map(|(_, value)| value.parse().expect("numeric content-length"))
            .expect("the exporter sends content-length");
        let mut body = vec![0; length];
        reader.read_exact(&mut body).expect("request body");
        Request {
            line: line.trim_end().to_owned(),
            headers,
            body,
        }
    }

    fn test_version() -> Version {
        Version::with_release("telemetry-test", BUILD, None).expect("no release")
    }

    /// The resource attributes of a decoded export, as key -> string value.
    fn resource_of(
        resource: Option<&opentelemetry_proto::tonic::resource::v1::Resource>,
    ) -> HashMap<String, String> {
        use opentelemetry_proto::tonic::common::v1::any_value::Value;
        resource
            .expect("the export has a resource")
            .attributes
            .iter()
            .filter_map(|kv| match kv.value.as_ref()?.value.as_ref()? {
                Value::StringValue(v) => Some((kv.key.clone(), v.clone())),
                _ => None,
            })
            .collect()
    }

    /// P7.1 (D-076): the resource on what is actually exported, traces and metrics, decoded:
    /// service.name kept, service.version the release when set else the build, the build's keys,
    /// and the SDK's own attributes not dropped.
    #[test]
    fn the_exported_resource_carries_the_version() {
        use opentelemetry::metrics::MeterProvider as _;
        use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
        use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
        use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
        use prost::Message as _;
        let sentinel = BuildInfo {
            build: "sentinel-a.7",
            commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        };
        for release in [None, Some("2027.01-alpha")] {
            let version = Version::with_release("telemetry-test", sentinel, release).unwrap();
            let (base, requests) = collector("200 OK");
            let (subscriber, telemetry) = build(version, Some(&base), &[]).expect("build");
            tracing::subscriber::with_default(subscriber, || {
                tracing::info_span!("resource_probe").in_scope(|| tracing::info!("probe"));
            });
            let meters = telemetry.exporter.as_ref().expect("exports").meters.clone();
            meters
                .meter("test")
                .u64_counter("resource_counter")
                .build()
                .add(1, &[]);
            telemetry.shutdown().expect("delivered");
            let got: Vec<Request> =
                std::iter::from_fn(|| requests.recv_timeout(Duration::from_secs(10)).ok())
                    .take(3)
                    .collect();
            let body = |line: &str| {
                &got.iter()
                    .find(|r| r.line == line)
                    .unwrap_or_else(|| panic!("no {line}"))
                    .body
            };
            let traces =
                ExportTraceServiceRequest::decode(body("POST /v1/traces HTTP/1.1").as_slice())
                    .expect("a trace export");
            let metrics =
                ExportMetricsServiceRequest::decode(body("POST /v1/metrics HTTP/1.1").as_slice())
                    .expect("a metrics export");
            let logs = ExportLogsServiceRequest::decode(body("POST /v1/logs HTTP/1.1").as_slice())
                .expect("a logs export");
            let exported = [
                resource_of(traces.resource_spans[0].resource.as_ref()),
                resource_of(metrics.resource_metrics[0].resource.as_ref()),
                resource_of(logs.resource_logs[0].resource.as_ref()),
            ];
            // P7.6a (D-081): every export names when the process started.
            let start = metrics
                .resource_metrics
                .iter()
                .flat_map(|r| &r.scope_metrics)
                .flat_map(|s| &s.metrics)
                .find(|m| m.name == START_TIME_METRIC)
                .expect("the start-time gauge");
            assert_eq!(start.unit, "s");
            let Some(opentelemetry_proto::tonic::metrics::v1::metric::Data::Gauge(g)) = &start.data
            else {
                panic!("a gauge: {start:?}");
            };
            let Some(opentelemetry_proto::tonic::metrics::v1::number_data_point::Value::AsDouble(
                v,
            )) = g.data_points[0].value
            else {
                panic!("a double: {g:?}");
            };
            assert!(
                (v - started_unix_s()).abs() < f64::EPSILON && v > 1.7e9,
                "{v}"
            );
            for attrs in exported {
                // G1.1 (D-078): one instance ID, the same on every signal of the process.
                assert_eq!(attrs[INSTANCE_KEY], instance_id());
                assert_eq!(attrs["service.name"], "telemetry-test");
                assert_eq!(
                    attrs["service.version"],
                    release.unwrap_or("sentinel-a.7"),
                    "{release:?}"
                );
                assert_eq!(attrs[BUILD_KEY], "sentinel-a.7");
                assert_eq!(attrs[COMMIT_KEY], sentinel.commit);
                assert_eq!(attrs.get(RELEASE_KEY).map(String::as_str), release);
                assert!(attrs.contains_key("telemetry.sdk.name"), "{attrs:?}");
            }
        }
    }

    fn contains(haystack: &[u8], needle: &str) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    }

    /// A port where nothing listens: bind one, then release it.
    fn closed_port_base() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let base = format!("http://{}", listener.local_addr().expect("local address"));
        drop(listener);
        base
    }

    #[test]
    fn shutdown_delivers_metrics_to_the_configured_endpoint() {
        use opentelemetry::metrics::MeterProvider as _;
        let (base, requests) = collector("200 OK");
        let (_subscriber, telemetry) = build(test_version(), Some(&base), &[]).expect("build");
        let meters = telemetry.exporter.as_ref().expect("exports").meters.clone();
        meters
            .meter("test")
            .u64_counter("probe_counter")
            .build()
            .add(3, &[]);
        telemetry.shutdown().expect("the metrics are delivered");
        let metrics = std::iter::from_fn(|| requests.recv_timeout(Duration::from_secs(10)).ok())
            .find(|r| r.line == "POST /v1/metrics HTTP/1.1")
            .expect("a metrics request arrives");
        assert!(
            contains(&metrics.body, "probe_counter"),
            "the metric is in the payload"
        );
        assert!(
            contains(&metrics.body, "telemetry-test"),
            "service.name is in the payload"
        );
    }

    /// M7: a collector that accepts and never answers doesn't slow what records spans: the batch
    /// queue is bounded and drops when full, and export runs on its own thread. Shutdown waits at
    /// most its timeouts, then reports the loss.
    #[test]
    fn a_hung_collector_never_slows_recording_and_bounds_shutdown() {
        use opentelemetry::metrics::MeterProvider as _;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let base = format!("http://{}", listener.local_addr().expect("local address"));
        let held = thread::spawn(move || {
            let streams: Vec<_> = listener.incoming().take(8).filter_map(Result::ok).collect();
            thread::sleep(Duration::from_secs(60));
            drop(streams);
        });
        let (subscriber, telemetry) = build(test_version(), Some(&base), &[]).expect("build");
        let meters = telemetry.exporter.as_ref().expect("exports").meters.clone();
        let counter = meters.meter("test").u64_counter("hung_counter").build();
        let started = Instant::now();
        tracing::subscriber::with_default(subscriber, || {
            for i in 0..10_000u64 {
                tracing::info_span!("hung_probe", i).in_scope(|| counter.add(1, &[]));
            }
        });
        let recording = started.elapsed();
        assert!(
            recording < Duration::from_secs(2),
            "10,000 spans took {recording:?}"
        );
        let stopping = Instant::now();
        assert!(
            telemetry.shutdown().is_err(),
            "undelivered telemetry is reported"
        );
        let shutdown = stopping.elapsed();
        eprintln!("recording {recording:?}, shutdown {shutdown:?}");
        assert!(
            shutdown < Duration::from_secs(8),
            "one export timeout, not four: {shutdown:?}"
        );
        drop(held);
    }

    #[test]
    fn a_traceparent_round_trips_and_nothing_else_is_read() {
        let (base, _requests) = collector("200 OK");
        let (subscriber, telemetry) = build(test_version(), Some(&base), &[]).expect("build");
        tracing::subscriber::with_default(subscriber, || {
            let caller = tracing::info_span!("caller");
            let header = traceparent(&caller).expect("an exported span has a traceparent");
            let trace = trace_id(&caller).unwrap();
            assert!(header.starts_with(&format!("00-{trace}-")), "{header}");
            let callee = tracing::info_span!(parent: None, "callee");
            set_remote_parent(&callee, Some(&header));
            assert_eq!(
                trace_id(&callee).as_deref(),
                Some(trace.as_str()),
                "joined the trace"
            );
            // OnlyTraceparent answers nothing but traceparent, so tracestate never arrives.
            let extractor = OnlyTraceparent(&header);
            assert_eq!(extractor.get("tracestate"), None);
            assert_eq!(extractor.get("baggage"), None);
            assert_eq!(extractor.keys(), vec!["traceparent"]);
            for bad in [None, Some(""), Some("00-zz-yy-01")] {
                let root = tracing::info_span!(parent: None, "root");
                set_remote_parent(&root, bad);
                assert_ne!(trace_id(&root).as_deref(), Some(trace.as_str()), "{bad:?}");
            }
        });
        drop(telemetry);
    }

    #[test]
    fn quieting_drops_only_the_named_event() {
        use std::sync::{Arc, Mutex};
        static QUIET: &[Quiet] = &[Quiet {
            target: "tower_sessions_core",
            level: tracing::Level::ERROR,
            contains: "store is full",
        }];
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = seen.clone();
        let writer = move || {
            struct W(Arc<Mutex<Vec<String>>>);
            impl std::io::Write for W {
                fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                    self.0
                        .lock()
                        .unwrap()
                        .push(String::from_utf8_lossy(buf).into_owned());
                    Ok(buf.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            W(sink.clone())
        };
        let subscriber = tracing_subscriber::registry().with(
            tracing_subscriber::fmt::layer()
                .with_writer(writer)
                .with_ansi(false)
                .with_filter(Quieting::new(QUIET)),
        );
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(target: "tower_sessions_core::session", error = "the session store is full");
            tracing::error!(target: "tower_sessions_core::session", error = "the database is gone");
            tracing::warn!(target: "tower_sessions_core::session", error = "the session store is full");
            tracing::error!(target: "voidforge_web::store", "the session store is full");
            tracing::debug!(target: "voidforge_web::store", "below INFO");
        });
        let seen = seen.lock().unwrap().join("");
        assert!(
            !seen.contains("ERROR tower_sessions_core::session: error=the session store is full"),
            "{seen}"
        );
        assert!(
            seen.contains("the database is gone"),
            "another error of that target still logs"
        );
        assert!(
            seen.contains("WARN tower_sessions_core::session"),
            "the same text at another level logs"
        );
        assert!(
            seen.contains("ERROR voidforge_web::store"),
            "the same text from another target logs"
        );
        assert!(!seen.contains("below INFO"));
    }

    /// P7.6c, D-083: sqlx's own events don't pass the shared filter (stderr and OTLP alike),
    /// except the two it keeps; anyone else's do. Each target and level here is one sqlx 0.9
    /// emits (D-083's list).
    #[test]
    fn sqlx_s_own_events_go_but_the_two_it_keeps() {
        use std::sync::{Arc, Mutex};
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = seen.clone();
        let writer = move || {
            struct W(Arc<Mutex<Vec<String>>>);
            impl std::io::Write for W {
                fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                    self.0
                        .lock()
                        .unwrap()
                        .push(String::from_utf8_lossy(buf).into_owned());
                    Ok(buf.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            W(sink.clone())
        };
        let subscriber = tracing_subscriber::registry().with(
            tracing_subscriber::fmt::layer()
                .with_writer(writer)
                .with_ansi(false)
                .with_filter(Quieting::new(&[])),
        );
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(target: "sqlx::query", "gone: slow statement");
            tracing::warn!(target: "sqlx::pool::acquire", "gone: slow acquire");
            tracing::info!(target: "sqlx_core::pool::inner", "gone: ping on idle");
            tracing::warn!(target: "sqlx_core::pool::inner", "gone: before_acquire");
            tracing::error!(target: "sqlx_core::pool::inner", "gone: after_connect");
            tracing::warn!(target: "sqlx_postgres::options::parse", "gone: connect parameter");
            tracing::warn!(target: "sqlx_postgres::options::pgpass", "gone: pgpass");
            tracing::info!(target: "sqlx::postgres::notice", "gone: a NOTICE");
            tracing::warn!(target: "sqlx_core::pool::connection", "kept: release check");
            tracing::warn!(target: "sqlx::postgres::notice", "kept: a WARNING");
            tracing::error!(target: "sqlx::postgres::notice", "kept: an ERROR notice");
            tracing::info!(target: "voidforge_store::pool", "kept: ours");
            tracing::info!(target: "sqlxish::x", "kept: another crate");
        });
        let seen = seen.lock().unwrap().join("");
        for line in seen.lines() {
            assert!(!line.contains("gone:"), "{line}");
        }
        for kept in [
            "release check",
            "a WARNING",
            "an ERROR notice",
            "kept: ours",
            "another crate",
        ] {
            assert!(seen.contains(kept), "{kept}: {seen}");
        }
    }

    #[test]
    fn shutdown_delivers_a_span_to_the_configured_endpoint() {
        let (base, requests) = collector("200 OK");
        let (subscriber, telemetry) =
            build(test_version(), Some(&format!("{base}/")), &[]).expect("build with an endpoint");
        assert!(telemetry.exports());
        let trace_id = tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("bootstrap_probe");
            let trace_id = trace_id(&span).expect("an exported span has a trace ID");
            span.in_scope(|| tracing::info!("inside the probe span"));
            trace_id
        });
        assert_eq!(trace_id.len(), 32);

        telemetry.shutdown().expect("the span is delivered");

        let request = std::iter::from_fn(|| requests.recv_timeout(Duration::from_secs(10)).ok())
            .find(|r| r.line == "POST /v1/traces HTTP/1.1")
            .expect("a trace export arrives");
        assert_eq!(
            request.header("content-type"),
            Some("application/x-protobuf")
        );
        assert!(
            contains(&request.body, "bootstrap_probe"),
            "the span name is in the payload"
        );
        assert!(
            contains(&request.body, "telemetry-test"),
            "service.name is in the payload"
        );
    }

    #[test]
    fn shutdown_reports_spans_it_could_not_deliver() {
        let base = closed_port_base();
        let (subscriber, telemetry) = build(test_version(), Some(&base), &[]).expect("build");
        tracing::subscriber::with_default(subscriber, || {
            tracing::info_span!("undeliverable").in_scope(|| tracing::info!("nobody listens"));
        });

        let started = Instant::now();
        let error = telemetry
            .shutdown()
            .expect_err("delivery to a closed port fails");
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "shutdown gives up, it does not hang"
        );
        let expected = format!("{base}/v1/traces");
        assert!(matches!(&error, Error::Delivery { endpoint, .. } if *endpoint == expected));
    }

    #[test]
    fn a_failed_flush_still_stops_the_exporter() {
        // Regression (P0.6 review): a failed flush used to skip shutdown, leaving the exporter
        // alive in the subscriber, so spans recorded after shutdown were still exported.
        let (base, requests) = collector("400 Bad Request");
        let (subscriber, telemetry) = build(test_version(), Some(&base), &[]).expect("build");
        let result = tracing::subscriber::with_default(subscriber, || {
            tracing::info_span!("before_shutdown")
                .in_scope(|| tracing::info!("rejected by the collector"));
            let result = telemetry.shutdown();
            tracing::info_span!("after_shutdown")
                .in_scope(|| tracing::info!("must not be exported"));
            result
        }); // the subscriber, holding the last provider handle, is dropped here

        assert!(
            matches!(result, Err(Error::Delivery { .. })),
            "the rejected flush is reported"
        );
        // The shutdown's exports: the spans, and the logs beside them.
        let flushed: Vec<Request> =
            std::iter::from_fn(|| requests.recv_timeout(Duration::from_secs(2)).ok()).collect();
        let spans = flushed
            .iter()
            .find(|r| r.line == "POST /v1/traces HTTP/1.1")
            .expect("the flush reaches the collector");
        assert!(contains(&spans.body, "before_shutdown"));
        // The batch worker exports every 5 seconds; a live exporter would send after_shutdown.
        let later = requests.recv_timeout(Duration::from_secs(7));
        assert!(
            later.is_err(),
            "no export after shutdown, but got {}",
            later.map(|r| r.line).unwrap_or_default()
        );
    }

    /// Every exported log record: (its body text, trace ID bytes, span ID bytes, target).
    fn exported_logs(requests: &[Request]) -> Vec<(String, Vec<u8>, Vec<u8>, String)> {
        use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
        use opentelemetry_proto::tonic::common::v1::any_value::Value;
        use prost::Message as _;
        requests
            .iter()
            .filter(|r| r.line == "POST /v1/logs HTTP/1.1")
            .flat_map(|r| {
                ExportLogsServiceRequest::decode(r.body.as_slice())
                    .expect("a logs export")
                    .resource_logs
            })
            .flat_map(|r| r.scope_logs)
            .flat_map(|s| s.log_records)
            .map(|l| {
                let body = match l.body.and_then(|b| b.value) {
                    Some(Value::StringValue(text)) => text,
                    other => format!("{other:?}"),
                };
                (body, l.trace_id, l.span_id, l.event_name)
            })
            .collect()
    }

    /// R2-4 (D-078): a line logged inside a span carries that span's trace and span ID; one
    /// outside every span carries none. Without the span layer's context activation (the mutant)
    /// the IDs are missing.
    #[test]
    fn a_log_record_carries_the_trace_and_span_of_the_span_it_is_logged_in() {
        use opentelemetry::trace::TraceContextExt as _;
        let (base, requests) = collector("200 OK");
        let (subscriber, telemetry) = build(test_version(), Some(&base), &[]).expect("build");
        let (trace, span_id) = tracing::subscriber::with_default(subscriber, || {
            tracing::info!("marker outside any span");
            let span = tracing::info_span!("correlated");
            let inner = tracing::info_span!(parent: &span, "inner");
            inner.in_scope(|| tracing::info!("marker inside the inner span"));
            let context = inner.context();
            let ids = context.span().span_context().clone();
            (
                ids.trace_id().to_bytes().to_vec(),
                ids.span_id().to_bytes().to_vec(),
            )
        });
        telemetry.shutdown().expect("delivered");
        let got: Vec<Request> =
            std::iter::from_fn(|| requests.recv_timeout(Duration::from_secs(2)).ok()).collect();
        let logs = exported_logs(&got);
        let inside = logs
            .iter()
            .find(|(body, ..)| body == "marker inside the inner span")
            .unwrap_or_else(|| panic!("the marker reached the collector: {logs:?}"));
        assert_eq!(inside.1, trace, "the inner span's trace");
        assert_eq!(inside.2, span_id, "the inner span itself, not its parent");
        let outside = logs
            .iter()
            .find(|(body, ..)| body == "marker outside any span")
            .expect("the outside marker reached the collector");
        assert!(
            outside.1.iter().all(|b| *b == 0) && outside.2.iter().all(|b| *b == 0),
            "no trace context outside a span: {outside:?}"
        );
    }

    /// R2-4 and D-047: the OTLP logs pass exactly stderr's events (the same `Quieting`), minus the
    /// exporters' own crates, which stderr still shows.
    #[test]
    fn otlp_logs_pass_what_stderr_passes_minus_the_exporters_own_crates() {
        static QUIET: &[Quiet] = &[Quiet {
            target: "tower_sessions_core",
            level: tracing::Level::ERROR,
            contains: "store is full",
        }];
        let (base, requests) = collector("200 OK");
        let (subscriber, telemetry) = build(test_version(), Some(&base), QUIET).expect("build");
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(target: "tower_sessions_core::session", error = "the session store is full", "quieted");
            tracing::error!(target: "tower_sessions_core::session", "kept from tower_sessions");
            tracing::info!(target: "opentelemetry_sdk::logs", "internal to the exporter");
            tracing::info!(target: "reqwest::connect", "internal to the client");
            tracing::debug!("below INFO");
            tracing::info!("an ordinary line");
        });
        telemetry.shutdown().expect("delivered");
        let got: Vec<Request> =
            std::iter::from_fn(|| requests.recv_timeout(Duration::from_secs(2)).ok()).collect();
        let bodies: Vec<String> = exported_logs(&got).into_iter().map(|l| l.0).collect();
        assert!(
            bodies.contains(&"an ordinary line".to_owned()),
            "{bodies:?}"
        );
        assert!(
            bodies.contains(&"kept from tower_sessions".to_owned()),
            "a crate merely named like tower still exports: {bodies:?}"
        );
        for gone in [
            "quieted",
            "internal to the exporter",
            "internal to the client",
            "below INFO",
        ] {
            assert!(!bodies.contains(&gone.to_owned()), "{gone}: {bodies:?}");
        }
        assert!(exporter_internal("opentelemetry_otlp::exporter"));
        assert!(exporter_internal("hyper_util::client"));
        assert!(!exporter_internal("voidforge_telemetry"));
        assert!(!exporter_internal("tower_http::trace"));
    }

    /// R2-7: under a flood of lines, at a collector that never answers, recording never waits:
    /// the log batch's queue is bounded and drops.
    #[test]
    fn a_flood_of_lines_at_a_hung_collector_never_slows_recording() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        let base = format!("http://{}", listener.local_addr().expect("local address"));
        let held = thread::spawn(move || {
            let streams: Vec<_> = listener.incoming().take(8).filter_map(Result::ok).collect();
            thread::sleep(Duration::from_secs(60));
            drop(streams);
        });
        let (_stderr_and_all, telemetry) = build(test_version(), Some(&base), &[]).expect("build");
        // stderr isn't what this measures: only the OTLP logs layer records.
        let otlp_only = build_logs_only(&telemetry);
        let started = Instant::now();
        tracing::subscriber::with_default(otlp_only, || {
            for i in 0..100_000u64 {
                tracing::info!(i, "flood");
            }
        });
        let recording = started.elapsed();
        assert!(
            recording < Duration::from_secs(2),
            "100,000 lines took {recording:?}"
        );
        drop(telemetry);
        drop(held);
    }

    /// Only the OTLP logs layer, on `telemetry`'s provider: what a flood costs the caller.
    fn build_logs_only(telemetry: &Telemetry) -> impl tracing::Subscriber + Send + Sync {
        let logs = &telemetry.exporter.as_ref().expect("exports").logs;
        tracing_subscriber::registry().with(
            opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge::new(logs)
                .with_filter(ForOtlpLogs(Quieting(&[]))),
        )
    }

    #[test]
    fn without_an_endpoint_it_logs_locally_and_exports_nothing() {
        let (subscriber, telemetry) =
            build(test_version(), None, &[]).expect("build without endpoint");
        assert!(!telemetry.exports());
        let trace_id = tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("offline");
            span.in_scope(|| tracing::info!("logged to stderr only"));
            trace_id(&span)
        });
        assert_eq!(
            trace_id, None,
            "nothing is exported, so there is no trace ID"
        );

        let started = Instant::now();
        telemetry.shutdown().expect("nothing to flush");
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_second_init_in_one_process_is_an_error() {
        let first = init("telemetry-test").expect("the first init succeeds");
        let second = init("telemetry-test").expect_err("the second init fails");
        assert!(matches!(second, Error::AlreadyInitialized(_)));
        first
            .shutdown()
            .expect("nothing was recorded, so shutdown succeeds");
    }
}
