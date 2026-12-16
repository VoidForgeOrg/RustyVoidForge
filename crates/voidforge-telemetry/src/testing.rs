//! In-memory capture of spans and metrics, for other crates' tests (feature `testing`; P5.1,
//! D-064). Never in a binary.
//!
//! [`capture`] installs, once per process, a global subscriber whose OpenTelemetry layer exports to
//! memory and a global meter provider that reads into memory. Global, because the host runs its
//! own thread, and once, so it works under nextest (a process per test) and plain `cargo test`
//! (threads in one process) alike. Tests sharing a process see each other's spans: find yours by
//! its trace id. Its filter is production's ([`crate::Quieting`], P7.6c): what it captures, spans
//! and the text of every event, is what a server would export.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData, ResourceMetrics};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
use tracing_subscriber::layer::{Layer as _, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;

pub use opentelemetry::Value;
pub use opentelemetry::trace::{SpanId, Status, TraceId};
pub use opentelemetry_sdk::trace::SpanData;

/// What the process has recorded.
#[derive(Debug)]
pub struct Captured {
    spans: InMemorySpanExporter,
    events: Arc<Mutex<Vec<String>>>,
    tracer: SdkTracerProvider,
    metrics: InMemoryMetricExporter,
    meters: SdkMeterProvider,
}

/// The process's capture, installed on first use.
///
/// # Panics
/// If another global subscriber was installed first.
pub fn capture() -> &'static Captured {
    static CAPTURED: OnceLock<Captured> = OnceLock::new();
    CAPTURED.get_or_init(|| {
        let spans = InMemorySpanExporter::default();
        let tracer = SdkTracerProvider::builder()
            .with_simple_exporter(spans.clone())
            .build();
        let metrics = InMemoryMetricExporter::default();
        let meters = SdkMeterProvider::builder()
            .with_reader(PeriodicReader::builder(metrics.clone()).build())
            .build();
        let events = Arc::<Mutex<Vec<String>>>::default();
        tracing_subscriber::registry()
            .with(crate::span_layer(tracer.tracer("test")).with_filter(crate::Quieting::new(&[])))
            .with(EventText(events.clone()).with_filter(crate::Quieting::new(&[])))
            .try_init()
            .expect("no other global subscriber in a test that captures");
        opentelemetry::global::set_meter_provider(meters.clone());
        Captured {
            spans,
            events,
            tracer,
            metrics,
            meters,
        }
    })
}

impl Captured {
    /// Every event logged so far that production's filter passes, as `level target field=value…`
    /// text.
    pub fn events(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Every finished span so far.
    pub fn spans(&self) -> Vec<SpanData> {
        let _ = self.tracer.force_flush();
        self.spans.get_finished_spans().unwrap_or_default()
    }

    /// The finished spans of one trace, by its hex id ([`crate::trace_id`]).
    pub fn trace(&self, id: &str) -> Vec<SpanData> {
        self.spans()
            .into_iter()
            .filter(|s| s.span_context.trace_id().to_string() == id)
            .collect()
    }

    /// Collects metrics now, and returns the latest reading of each.
    fn read(&self) -> Vec<ResourceMetrics> {
        self.metrics.reset();
        let _ = self.meters.force_flush();
        self.metrics.get_finished_metrics().unwrap_or_default()
    }

    /// The data points of the metric `name` now, as (value, attributes as `key=value` text): a
    /// gauge's or a sum's value, a histogram's count.
    pub fn points(&self, name: &str) -> Vec<(f64, Vec<String>)> {
        let mut out = Vec::new();
        for rm in self.read() {
            for scope in rm.scope_metrics() {
                for m in scope.metrics().filter(|m| m.name() == name) {
                    push_points(m.data(), &mut out);
                }
            }
        }
        out
    }
}

impl Captured {
    /// The bucket counts of the histogram `name` now, one list per data point, with its bounds.
    pub fn buckets(&self, name: &str) -> Vec<(Vec<f64>, Vec<u64>)> {
        let mut out = Vec::new();
        for rm in self.read() {
            for scope in rm.scope_metrics() {
                for m in scope.metrics().filter(|m| m.name() == name) {
                    if let AggregatedMetrics::F64(MetricData::Histogram(h)) = m.data() {
                        for p in h.data_points() {
                            out.push((p.bounds().collect(), p.bucket_counts().collect()));
                        }
                    }
                }
            }
        }
        out
    }

    /// The (count, sum) of the histogram `name` now, one pair per data point.
    pub fn histograms(&self, name: &str) -> Vec<(u64, f64)> {
        let mut out = Vec::new();
        for rm in self.read() {
            for scope in rm.scope_metrics() {
                for m in scope.metrics().filter(|m| m.name() == name) {
                    if let AggregatedMetrics::F64(MetricData::Histogram(h)) = m.data() {
                        out.extend(h.data_points().map(|p| (p.count(), p.sum())));
                    }
                }
            }
        }
        out
    }
}

/// A meter provider of a test's own, read in memory: for a test that must count exactly its own
/// recordings while other tests in the process record through the global one (P7.6a).
#[derive(Debug)]
pub struct Local {
    exporter: InMemoryMetricExporter,
    provider: SdkMeterProvider,
}

impl Default for Local {
    fn default() -> Self {
        let exporter = InMemoryMetricExporter::default();
        let provider = SdkMeterProvider::builder()
            .with_reader(PeriodicReader::builder(exporter.clone()).build())
            .build();
        Self { exporter, provider }
    }
}

impl Local {
    /// A meter of this provider.
    pub fn meter(&self, name: &'static str) -> opentelemetry::metrics::Meter {
        use opentelemetry::metrics::MeterProvider as _;
        self.provider.meter(name)
    }

    /// The data points of the metric `name` now, as [`Captured::points`] gives them, with each
    /// point's attributes sorted.
    pub fn points(&self, name: &str) -> Vec<(f64, Vec<String>)> {
        self.exporter.reset();
        let _ = self.provider.force_flush();
        let mut out = Vec::new();
        for rm in self.exporter.get_finished_metrics().unwrap_or_default() {
            for scope in rm.scope_metrics() {
                for m in scope.metrics().filter(|m| m.name() == name) {
                    push_points(m.data(), &mut out);
                }
            }
        }
        for (_, a) in &mut out {
            a.sort();
        }
        out
    }

    /// Every attribute key recorded on the metric `name`.
    pub fn keys(&self, name: &str) -> std::collections::BTreeSet<String> {
        self.points(name)
            .into_iter()
            .flat_map(|(_, a)| a)
            .filter_map(|a| a.split_once('=').map(|(k, _)| k.to_owned()))
            .collect()
    }
}

fn attrs<'a>(kv: impl Iterator<Item = &'a opentelemetry::KeyValue>) -> Vec<String> {
    kv.map(|kv| format!("{}={}", kv.key, kv.value)).collect()
}

#[allow(clippy::cast_precision_loss)] // test readings, far below 2^52
fn push_points(data: &AggregatedMetrics, out: &mut Vec<(f64, Vec<String>)>) {
    macro_rules! points {
        ($d:expr, $conv:expr) => {
            match $d {
                MetricData::Gauge(g) => {
                    for p in g.data_points() {
                        out.push(($conv(p.value()), attrs(p.attributes())));
                    }
                }
                MetricData::Sum(s) => {
                    for p in s.data_points() {
                        out.push(($conv(p.value()), attrs(p.attributes())));
                    }
                }
                MetricData::Histogram(h) => {
                    for p in h.data_points() {
                        out.push((p.count() as f64, attrs(p.attributes())));
                    }
                }
                MetricData::ExponentialHistogram(h) => {
                    for p in h.data_points() {
                        out.push((p.count() as f64, attrs(p.attributes())));
                    }
                }
            }
        };
    }
    match data {
        AggregatedMetrics::F64(d) => points!(d, |v: f64| v),
        AggregatedMetrics::U64(d) => points!(d, |v: u64| v as f64),
        AggregatedMetrics::I64(d) => points!(d, |v: i64| v as f64),
    }
}

/// A fake OTLP/HTTP collector for tests of a real binary (P7.3, D-078): it records and decodes
/// every export, and can answer at once, hold every request until released, or never answer.
pub mod collector {
    use std::collections::HashMap;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceRequest;
    use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
    use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
    use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
    pub use opentelemetry_proto::tonic::logs::v1::LogRecord;
    use opentelemetry_proto::tonic::resource::v1::Resource;
    pub use opentelemetry_proto::tonic::trace::v1::{
        Span, Status, span::Event, status::StatusCode,
    };
    use prost::Message as _;

    /// How the collector answers.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Mode {
        /// Answers 200 at once.
        Answer,
        /// Records each request, then waits for [`Collector::release`] before answering.
        Hold,
        /// Records each request and never answers.
        Hang,
        /// Answers 503 at once: every export fails.
        Reject,
    }

    /// One export as it arrived.
    #[derive(Debug, Clone)]
    pub struct Export {
        /// The request path, e.g. `/v1/traces`.
        pub path: String,
        /// When it arrived.
        pub at: Instant,
        /// The protobuf body.
        pub body: Vec<u8>,
    }

    #[derive(Debug)]
    struct Shared {
        mode: Mutex<Mode>,
        released: Condvar,
        exports: Mutex<Vec<Export>>,
        arrived: Condvar,
    }

    impl Shared {
        fn mode(&self) -> std::sync::MutexGuard<'_, Mode> {
            self.mode.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    /// The collector, on a free local port, for the life of the test process.
    #[derive(Debug, Clone)]
    pub struct Collector {
        base: String,
        shared: Arc<Shared>,
    }

    impl Collector {
        /// A collector that answers every export with 200.
        ///
        /// # Panics
        /// If no local port can be bound.
        #[must_use]
        pub fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
            let base = format!("http://{}", listener.local_addr().expect("local address"));
            let shared = Arc::new(Shared {
                mode: Mutex::new(Mode::Answer),
                released: Condvar::new(),
                exports: Mutex::new(Vec::new()),
                arrived: Condvar::new(),
            });
            let accepting = shared.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let shared = accepting.clone();
                    std::thread::spawn(move || serve_connection(&stream, &shared));
                }
            });
            Self { base, shared }
        }

        /// The base URL, for `OTEL_EXPORTER_OTLP_ENDPOINT`.
        #[must_use]
        pub fn base(&self) -> &str {
            &self.base
        }

        /// From now on, hold every request until [`release`](Self::release).
        pub fn hold(&self) {
            *self.shared.mode() = Mode::Hold;
        }

        /// From now on, answer every export with 503.
        pub fn reject(&self) {
            *self.shared.mode() = Mode::Reject;
        }

        /// From now on, never answer.
        pub fn hang(&self) {
            *self.shared.mode() = Mode::Hang;
        }

        /// Answers the held requests, and every later one at once.
        pub fn release(&self) {
            *self.shared.mode() = Mode::Answer;
            self.shared.released.notify_all();
        }

        /// Every export so far.
        #[must_use]
        pub fn exports(&self) -> Vec<Export> {
            self.shared
                .exports
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        /// Waits, at most `within`, until an export arrived after `since`; whether one did.
        #[must_use]
        pub fn wait_for_export_after(&self, since: Instant, within: Duration) -> bool {
            let deadline = Instant::now() + within;
            let mut exports = self
                .shared
                .exports
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            loop {
                if exports.iter().any(|e| e.at > since) {
                    return true;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                exports = self
                    .shared
                    .arrived
                    .wait_timeout(exports, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }

        /// Every exported span, with its resource's string attributes.
        #[must_use]
        pub fn spans(&self) -> Vec<(HashMap<String, String>, Span)> {
            let mut out = Vec::new();
            for export in self.exports().iter().filter(|e| e.path == "/v1/traces") {
                let request = ExportTraceServiceRequest::decode(export.body.as_slice())
                    .expect("a trace export decodes");
                for resource in request.resource_spans {
                    let attrs = attributes(resource.resource.as_ref());
                    for scope in resource.scope_spans {
                        out.extend(scope.spans.into_iter().map(|s| (attrs.clone(), s)));
                    }
                }
            }
            out
        }

        /// The exported log records whose body says `text`.
        #[must_use]
        pub fn logs_saying(&self, text: &str) -> Vec<LogRecord> {
            self.logs()
                .into_iter()
                .map(|(_, log)| log)
                .filter(|log| text_of(log.body.as_ref()).contains(text))
                .collect()
        }

        /// Every exported log record, with its resource's string attributes.
        #[must_use]
        pub fn logs(&self) -> Vec<(HashMap<String, String>, LogRecord)> {
            let mut out = Vec::new();
            for export in self.exports().iter().filter(|e| e.path == "/v1/logs") {
                let request = ExportLogsServiceRequest::decode(export.body.as_slice())
                    .expect("a logs export decodes");
                for resource in request.resource_logs {
                    let attrs = attributes(resource.resource.as_ref());
                    for scope in resource.scope_logs {
                        out.extend(scope.log_records.into_iter().map(|l| (attrs.clone(), l)));
                    }
                }
            }
            out
        }

        /// Every metrics export's resource string attributes.
        #[must_use]
        pub fn metric_resources(&self) -> Vec<HashMap<String, String>> {
            self.exports()
                .iter()
                .filter(|e| e.path == "/v1/metrics")
                .flat_map(|export| {
                    ExportMetricsServiceRequest::decode(export.body.as_slice())
                        .expect("a metrics export decodes")
                        .resource_metrics
                })
                .map(|r| attributes(r.resource.as_ref()))
                .collect()
        }
    }

    impl Collector {
        /// Every metric data point exported, as (metric name, its attributes as text, its value
        /// as text: a number's, or a histogram's count), oldest first (P7.6c).
        #[must_use]
        pub fn metric_points(&self) -> Vec<(String, HashMap<String, String>, String)> {
            use opentelemetry_proto::tonic::metrics::v1::metric::Data;
            use opentelemetry_proto::tonic::metrics::v1::number_data_point::Value;
            let number = |v: Option<&Value>| match v {
                Some(Value::AsInt(i)) => i.to_string(),
                Some(Value::AsDouble(d)) => d.to_string(),
                None => String::new(),
            };
            let labels = |kv: &[KeyValue]| {
                kv.iter()
                    .map(|kv| (kv.key.clone(), text(kv.value.as_ref())))
                    .collect::<HashMap<_, _>>()
            };
            let mut out = Vec::new();
            for export in self.exports().iter().filter(|e| e.path == "/v1/metrics") {
                let request = ExportMetricsServiceRequest::decode(export.body.as_slice())
                    .expect("a metrics export decodes");
                for scope in request
                    .resource_metrics
                    .into_iter()
                    .flat_map(|r| r.scope_metrics)
                {
                    for m in scope.metrics {
                        match m.data {
                            Some(Data::Gauge(g)) => out.extend(g.data_points.iter().map(|p| {
                                (
                                    m.name.clone(),
                                    labels(&p.attributes),
                                    number(p.value.as_ref()),
                                )
                            })),
                            Some(Data::Sum(g)) => out.extend(g.data_points.iter().map(|p| {
                                (
                                    m.name.clone(),
                                    labels(&p.attributes),
                                    number(p.value.as_ref()),
                                )
                            })),
                            Some(Data::Histogram(h)) => out.extend(h.data_points.iter().map(|p| {
                                (m.name.clone(), labels(&p.attributes), p.count.to_string())
                            })),
                            _ => {}
                        }
                    }
                }
            }
            out
        }
    }

    /// A base URL where nothing listens: an export to it is refused at once.
    ///
    /// # Panics
    /// If no local port can be bound.
    #[must_use]
    pub fn refused_base() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a local port");
        format!("http://{}", listener.local_addr().expect("local address"))
    }

    fn text_of(value: Option<&AnyValue>) -> String {
        text(value)
    }

    /// A string attribute's value, or the text of another value.
    #[must_use]
    pub fn text(value: Option<&AnyValue>) -> String {
        match value.and_then(|v| v.value.as_ref()) {
            Some(any_value::Value::StringValue(s)) => s.clone(),
            Some(other) => format!("{other:?}"),
            None => String::new(),
        }
    }

    /// The value of `key` among `attributes`, as text.
    #[must_use]
    pub fn attribute(attributes: &[KeyValue], key: &str) -> Option<String> {
        attributes
            .iter()
            .find(|kv| kv.key == key)
            .map(|kv| text(kv.value.as_ref()))
    }

    fn attributes(resource: Option<&Resource>) -> HashMap<String, String> {
        resource
            .map(|r| {
                r.attributes
                    .iter()
                    .map(|kv| (kv.key.clone(), text(kv.value.as_ref())))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Reads requests off one connection until it closes, answering each as the mode says.
    fn serve_connection(stream: &TcpStream, shared: &Shared) {
        let mut reader = BufReader::new(stream);
        loop {
            let Some((path, body)) = read_request(&mut reader) else {
                return;
            };
            {
                let mut exports = shared
                    .exports
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                exports.push(Export {
                    path,
                    at: Instant::now(),
                    body,
                });
                shared.arrived.notify_all();
            }
            let mut mode = shared.mode();
            let mut status = "200 OK";
            let hang = loop {
                match *mode {
                    Mode::Answer => break false,
                    Mode::Reject => {
                        status = "503 Service Unavailable";
                        break false;
                    }
                    Mode::Hang => break true,
                    Mode::Hold => {
                        mode = shared
                            .released
                            .wait(mode)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                }
            };
            drop(mode);
            if hang {
                // Keep the connection open and silent until the process ends.
                loop {
                    std::thread::park();
                }
            }
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/x-protobuf\r\ncontent-length: 0\r\n\r\n"
            );
            if (&*stream).write_all(answer.as_bytes()).is_err() {
                return;
            }
        }
    }

    fn read_request(reader: &mut BufReader<&TcpStream>) -> Option<(String, Vec<u8>)> {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let path = line.split_whitespace().nth(1)?.to_owned();
        let mut length = 0;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).ok()?;
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((key, value)) = header.split_once(':')
                && key.trim().eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().ok()?;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        Some((path, body))
    }
}

/// Records each event's level, target and fields as text.
struct EventText(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for EventText {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write as _;
                let _ = write!(self.0, " {}={value:?}", field.name());
            }
        }
        let meta = event.metadata();
        let mut text = Text(format!("{} {}", meta.level(), meta.target()));
        event.record(&mut text);
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text.0);
    }
}
