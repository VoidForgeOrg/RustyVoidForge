//! The HTTP server metrics both apps record (P7.6a, D-081; feature `http`, off by default so the
//! bots and replay don't pull in axum).
//!
//! [`metered`] is the outermost layer. It records exactly one `http.server.request.duration`
//! observation for every response the app sends: a panic's 500, a write fence's 503, a 404 for
//! no route, a HEAD and a body over the limit included (R1's bar 1). It can see the route only
//! because [`fill_route`], a `route_layer`, writes the matched template into a slot that
//! [`metered`] put in the request's extensions first: the slot is shared, so a handler that panics
//! after the route matched still leaves its route behind.
//!
//! An error response says what it was by carrying a [`Coded`] extension, set by the one helper
//! that writes error bodies (R1's bar 2). [`metered`] reads it for `error.type` and, where the app
//! asks for it, counts the response on `voidforge.api.refusals`.
//!
//! Every label value is a route template or a `&'static str` from a closed list: never a path, a
//! query, a header or a body (D-047).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use axum::extract::{MatchedPath, Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::Response;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram, Meter};

/// The request duration's bucket boundaries, in seconds: from 1 ms (a typical read) to 30 s,
/// above the longest bound a request can legitimately take (registration's 20 s, R1's bar 7).
pub const DURATION_BOUNDS_S: [f64; 14] = [
    0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
];

/// What an error response was: its wire code and, when there's a finer one, its cause (a
/// dependency's timeout, a panic, the write fence). Both come from closed lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coded {
    /// The `code` in the body the client saw.
    pub code: &'static str,
    /// The closed cause, when finer than the code (`dex_timeout`, `panic`, `fenced`, …).
    pub cause: Option<&'static str>,
}

impl Coded {
    /// The `error.type` of a 5xx: the cause, else the code (semconv: low cardinality, the most
    /// specific known reason).
    #[must_use]
    pub fn error_type(&self) -> &'static str {
        self.cause.unwrap_or(self.code)
    }
}

/// The matched route template, written by [`fill_route`] for [`metered`] to read.
#[derive(Debug, Clone, Default)]
pub struct RouteSlot(Arc<Mutex<Option<Arc<str>>>>);

impl RouteSlot {
    fn set(&self, route: &str) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::from(route));
    }

    /// The template, if a route matched.
    #[must_use]
    pub fn get(&self) -> Option<Arc<str>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// One app's HTTP instruments.
#[derive(Debug)]
pub struct HttpMetrics {
    duration: Histogram<f64>,
    refusals: Option<Counter<u64>>,
}

impl HttpMetrics {
    /// The instruments, from `meter`. With `refusals`, every response carrying a [`Coded`] is
    /// also counted on `voidforge.api.refusals` (serve's API).
    #[must_use]
    pub fn new(meter: &Meter, refusals: bool) -> Self {
        let duration = meter
            .f64_histogram("http.server.request.duration")
            .with_unit("s")
            .with_description("Duration of HTTP server requests")
            .with_boundaries(DURATION_BOUNDS_S.to_vec())
            .build();
        let refusals = refusals.then(|| {
            meter
                .u64_counter("voidforge.api.refusals")
                .with_unit("{response}")
                .with_description(
                    "Responses that carried an error code, by route, code and (5xx) cause",
                )
                .build()
        });
        Self { duration, refusals }
    }

    /// Records one response.
    pub fn record(
        &self,
        method: &Method,
        route: Option<&str>,
        status: u16,
        coded: Option<Coded>,
        elapsed_s: f64,
    ) {
        let mut attrs = Vec::with_capacity(4);
        attrs.push(KeyValue::new("http.request.method", method_label(method)));
        if let Some(route) = route {
            attrs.push(KeyValue::new("http.route", route.to_owned()));
        }
        attrs.push(KeyValue::new(
            "http.response.status_code",
            i64::from(status),
        ));
        let error_type = (status >= 500).then(|| match coded {
            Some(c) => c.error_type(),
            None => status_text(status),
        });
        if let Some(t) = error_type {
            attrs.push(KeyValue::new("error.type", t));
        }
        self.duration.record(elapsed_s, &attrs);
        if let (Some(counter), Some(c)) = (&self.refusals, coded) {
            let mut attrs = Vec::with_capacity(3);
            if let Some(route) = route {
                attrs.push(KeyValue::new("http.route", route.to_owned()));
            }
            attrs.push(KeyValue::new("error.code", c.code));
            if let Some(t) = error_type {
                attrs.push(KeyValue::new("error.type", t));
            }
            counter.add(1, &attrs);
        }
    }
}

/// semconv's known methods, else `_OTHER`: a client's invented method never becomes a label.
#[must_use]
pub fn method_label(method: &Method) -> &'static str {
    match *method {
        Method::CONNECT => "CONNECT",
        Method::DELETE => "DELETE",
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        Method::PATCH => "PATCH",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::TRACE => "TRACE",
        _ => "_OTHER",
    }
}

/// A 5xx without a [`Coded`]: its status as text (semconv's fallback), from a fixed list.
fn status_text(status: u16) -> &'static str {
    match status {
        500 => "500",
        501 => "501",
        502 => "502",
        503 => "503",
        504 => "504",
        _ => "_OTHER",
    }
}

/// The outermost layer: one observation per response (see the module doc). Use with
/// `axum::middleware::from_fn_with_state(metrics, metered)`.
pub async fn metered(
    State(metrics): State<Arc<HttpMetrics>>,
    mut request: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let slot = RouteSlot::default();
    request.extensions_mut().insert(slot.clone());
    let response = next.run(request).await;
    metrics.record(
        &method,
        slot.get().as_deref(),
        response.status().as_u16(),
        response.extensions().get::<Coded>().copied(),
        started.elapsed().as_secs_f64(),
    );
    response
}

/// A `route_layer`: writes the matched template into [`metered`]'s slot before the handler runs.
pub async fn fill_route(path: MatchedPath, request: Request, next: Next) -> Response {
    if let Some(slot) = request.extensions().get::<RouteSlot>() {
        slot.set(path.as_str());
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry::metrics::MeterProvider as _;
    use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
    use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};

    fn provider() -> (SdkMeterProvider, InMemoryMetricExporter) {
        let exporter = InMemoryMetricExporter::default();
        let provider = SdkMeterProvider::builder()
            .with_reader(PeriodicReader::builder(exporter.clone()).build())
            .build();
        (provider, exporter)
    }

    /// (count, attributes) of each data point of `name`.
    fn points(
        provider: &SdkMeterProvider,
        exporter: &InMemoryMetricExporter,
        name: &str,
    ) -> Vec<(u64, Vec<String>)> {
        exporter.reset();
        provider.force_flush().unwrap();
        let mut out = Vec::new();
        for rm in exporter.get_finished_metrics().unwrap() {
            for scope in rm.scope_metrics() {
                for m in scope.metrics().filter(|m| m.name() == name) {
                    match m.data() {
                        AggregatedMetrics::F64(MetricData::Histogram(h)) => {
                            for p in h.data_points() {
                                let mut a: Vec<String> = p
                                    .attributes()
                                    .map(|kv| format!("{}={}", kv.key, kv.value))
                                    .collect();
                                a.sort();
                                out.push((p.count(), a));
                            }
                        }
                        AggregatedMetrics::U64(MetricData::Sum(s)) => {
                            for p in s.data_points() {
                                let mut a: Vec<String> = p
                                    .attributes()
                                    .map(|kv| format!("{}={}", kv.key, kv.value))
                                    .collect();
                                a.sort();
                                out.push((p.value(), a));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn one_point_per_response_with_closed_labels() {
        let (provider, exporter) = provider();
        let m = HttpMetrics::new(&provider.meter("t"), true);
        m.record(&Method::GET, Some("/planets/{id}"), 200, None, 0.001);
        m.record(
            &Method::POST,
            Some("/register"),
            500,
            Some(Coded {
                code: "internal",
                cause: Some("dex_timeout"),
            }),
            5.0,
        );
        m.record(
            &Method::from_bytes(b"BREW").unwrap(),
            None,
            404,
            Some(Coded {
                code: "not_found",
                cause: None,
            }),
            0.0,
        );
        let d = points(&provider, &exporter, "http.server.request.duration");
        assert_eq!(
            d,
            vec![
                (
                    1,
                    vec![
                        "error.type=dex_timeout".to_owned(),
                        "http.request.method=POST".to_owned(),
                        "http.response.status_code=500".to_owned(),
                        "http.route=/register".to_owned(),
                    ]
                ),
                (
                    1,
                    vec![
                        "http.request.method=GET".to_owned(),
                        "http.response.status_code=200".to_owned(),
                        "http.route=/planets/{id}".to_owned(),
                    ]
                ),
                (
                    1,
                    vec![
                        "http.request.method=_OTHER".to_owned(),
                        "http.response.status_code=404".to_owned(),
                    ]
                ),
            ]
        );
        let r = points(&provider, &exporter, "voidforge.api.refusals");
        assert_eq!(
            r,
            vec![
                (
                    1,
                    vec![
                        "error.code=internal".to_owned(),
                        "error.type=dex_timeout".to_owned(),
                        "http.route=/register".to_owned(),
                    ]
                ),
                (1, vec!["error.code=not_found".to_owned()]),
            ]
        );
    }

    #[test]
    fn a_5xx_without_a_code_has_its_status_as_error_type_and_no_refusal() {
        let (provider, exporter) = provider();
        let m = HttpMetrics::new(&provider.meter("t"), true);
        m.record(&Method::GET, None, 502, None, 0.0);
        let d = points(&provider, &exporter, "http.server.request.duration");
        assert!(d[0].1.contains(&"error.type=502".to_owned()), "{d:?}");
        assert!(points(&provider, &exporter, "voidforge.api.refusals").is_empty());
    }

    #[test]
    fn without_refusals_only_the_duration_is_recorded() {
        let (provider, exporter) = provider();
        let m = HttpMetrics::new(&provider.meter("t"), false);
        m.record(
            &Method::GET,
            Some("/"),
            400,
            Some(Coded {
                code: "x",
                cause: None,
            }),
            0.0,
        );
        assert_eq!(
            points(&provider, &exporter, "http.server.request.duration").len(),
            1
        );
        assert!(points(&provider, &exporter, "voidforge.api.refusals").is_empty());
    }

    #[test]
    fn the_status_is_an_int() {
        let (provider, exporter) = provider();
        let m = HttpMetrics::new(&provider.meter("t"), false);
        m.record(&Method::GET, None, 200, None, 0.0);
        exporter.reset();
        provider.force_flush().unwrap();
        let rm = exporter.get_finished_metrics().unwrap();
        let mut seen = false;
        for rm in rm {
            for scope in rm.scope_metrics() {
                for m in scope.metrics() {
                    if let AggregatedMetrics::F64(MetricData::Histogram(h)) = m.data() {
                        for p in h.data_points() {
                            for kv in p.attributes() {
                                if kv.key.as_str() == "http.response.status_code" {
                                    assert!(matches!(kv.value, opentelemetry::Value::I64(200)));
                                    seen = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(seen);
    }
}
