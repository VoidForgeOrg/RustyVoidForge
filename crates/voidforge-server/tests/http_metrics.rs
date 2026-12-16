//! P7.6a (D-081; R1's bars 1, 2, 4 and 7): the API's HTTP metrics. One outermost layer records
//! exactly one `http.server.request.duration` observation for every response, a panic's 500, the
//! write fence's 503, a 404 for no route, a HEAD and a body over the limit included; a panicking
//! handler keeps its route; every response carrying an error code is one `voidforge.api.refusals`
//! increment, so the refusals equal the non-2xx count; no path, query or body ever becomes a label.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};
use voidforge_api_types::error::ErrorCode;
use voidforge_server::api::error::{ApiError, ApiJson};
use voidforge_server::api::{fenced, layered, metered_with};
use voidforge_store::fence::WriteFence;
use voidforge_telemetry::testing::Local;

const DURATION: &str = "http.server.request.duration";
const REFUSALS: &str = "voidforge.api.refusals";

async fn ok() -> &'static str {
    "ok"
}

async fn conflict() -> Result<&'static str, ApiError> {
    Err(ApiError::new(
        ErrorCode::IdempotencyKeyConflict,
        "a different command",
    ))
}

async fn boom() -> &'static str {
    panic!("a handler bug")
}

async fn body(ApiJson(_): ApiJson<serde_json::Value>) -> &'static str {
    "ok"
}

async fn serve(local: &Local, fence: Arc<WriteFence>) -> String {
    let app = metered_with(
        fenced(
            layered(
                Router::new()
                    .route("/planets/{id}", get(ok))
                    .route("/commands", post(conflict))
                    .route("/boom", get(boom))
                    .route("/body", post(body)),
            ),
            fence,
        ),
        &local.meter("test"),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn total(points: &[(f64, Vec<String>)]) -> f64 {
    points.iter().map(|(v, _)| v).sum()
}

/// The points whose attributes include all of `want`.
fn with(points: &[(f64, Vec<String>)], want: &[&str]) -> f64 {
    points
        .iter()
        .filter(|(_, a)| want.iter().all(|w| a.iter().any(|x| x == w)))
        .map(|(v, _)| v)
        .sum()
}

#[tokio::test]
async fn every_response_is_one_observation_and_every_coded_one_a_refusal() {
    let local = Local::default();
    let fence = WriteFence::new();
    let base = serve(&local, fence.clone()).await;
    let http = reqwest::Client::new();
    let status = |r: reqwest::Response| r.status().as_u16();

    assert_eq!(
        status(
            http.get(format!("{base}/planets/123456?secret=x"))
                .send()
                .await
                .unwrap()
        ),
        200
    );
    assert_eq!(
        status(http.post(format!("{base}/commands")).send().await.unwrap()),
        422
    );
    assert_eq!(
        status(http.get(format!("{base}/nope/abc")).send().await.unwrap()),
        404
    );
    assert_eq!(
        status(
            http.head(format!("{base}/planets/123456"))
                .send()
                .await
                .unwrap()
        ),
        404
    );
    let big = format!("{{\"x\":\"{}\"}}", "a".repeat(3 * 1024 * 1024));
    let r = http
        .post(format!("{base}/body"))
        .header("content-type", "application/json")
        .body(big)
        .send()
        .await
        .unwrap();
    let over_limit = status(r);
    assert!((400..500).contains(&over_limit), "{over_limit}");
    assert_eq!(
        status(http.get(format!("{base}/boom")).send().await.unwrap()),
        500
    );
    fence.close_now();
    assert_eq!(
        status(http.post(format!("{base}/commands")).send().await.unwrap()),
        503
    );

    let d = local.points(DURATION);
    let r = local.points(REFUSALS);
    assert!((total(&d) - 7.0).abs() < f64::EPSILON, "one each: {d:#?}");
    // Every non-2xx carries a code: the refusals are exactly the non-2xx observations.
    let non_2xx = total(&d) - with(&d, &["http.response.status_code=200"]);
    assert!((total(&r) - non_2xx).abs() < f64::EPSILON, "{r:#?}\n{d:#?}");

    // The panic keeps its route and says it was a panic; the fence's 503 says it was fenced.
    assert!(
        (with(
            &d,
            &[
                "http.route=/boom",
                "http.response.status_code=500",
                "error.type=panic"
            ]
        ) - 1.0)
            .abs()
            < f64::EPSILON,
        "{d:#?}"
    );
    assert!(
        (with(
            &r,
            &[
                "http.route=/boom",
                "error.code=internal",
                "error.type=panic"
            ]
        ) - 1.0)
            .abs()
            < f64::EPSILON,
        "{r:#?}"
    );
    assert!(
        (with(&d, &["http.response.status_code=503", "error.type=fenced"]) - 1.0).abs()
            < f64::EPSILON,
        "{d:#?}"
    );
    // No route matched: no route label at all, never the path.
    assert!(
        (with(&r, &["error.code=not_found"]) - 2.0).abs() < f64::EPSILON,
        "the unmatched GET and the HEAD: {r:#?}"
    );
    for (_, attrs) in d.iter().chain(&r) {
        if attrs.contains(&"error.code=not_found".to_owned())
            || attrs.contains(&"http.request.method=HEAD".to_owned())
        {
            assert!(
                !attrs.iter().any(|a| a.starts_with("http.route=")),
                "{attrs:?}"
            );
        }
    }

    // Closed label keys, and nothing the client sent.
    let allowed: BTreeSet<String> = [
        "http.request.method",
        "http.route",
        "http.response.status_code",
        "error.type",
    ]
    .map(str::to_owned)
    .into();
    assert!(
        local.keys(DURATION).is_subset(&allowed),
        "{:?}",
        local.keys(DURATION)
    );
    let allowed: BTreeSet<String> = ["http.route", "error.code", "error.type"]
        .map(str::to_owned)
        .into();
    assert!(
        local.keys(REFUSALS).is_subset(&allowed),
        "{:?}",
        local.keys(REFUSALS)
    );
    for (_, attrs) in d.iter().chain(&r) {
        for a in attrs {
            for leaked in ["secret", "123456", "nope", "abc", "aaaa"] {
                assert!(!a.contains(leaked), "{a}");
            }
        }
    }
}
