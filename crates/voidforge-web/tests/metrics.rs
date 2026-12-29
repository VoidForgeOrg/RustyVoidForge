//! P7.6a (D-081; R1's bar 9): `voidforge.web.logins` counts every exit of `/login` and
//! `/callback` under a closed outcome (and a refusal's closed reason), and the web's HTTP layer
//! records one `http.server.request.duration` observation per response, by route template, never
//! the path or the query. `failed` (the web app's own store or randomness failures) has no stand-in
//! that can stage it; each such exit is typed `LoginOutcome::Failed`, so the compiler keeps the set
//! closed.

use crate::common;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{Options, World, now};
use serde_json::json;
use voidforge_telemetry::testing::{Captured, capture};

const LOGINS: &str = "voidforge.web.logins";
const DURATION: &str = "http.server.request.duration";

/// The count of `name`'s points whose attributes include all of `want`.
fn count(c: &Captured, name: &str, want: &[&str]) -> f64 {
    c.points(name)
        .iter()
        .filter(|(_, a)| want.iter().all(|w| a.iter().any(|x| x == w)))
        .map(|(v, _)| v)
        .sum()
}

/// Runs `step`, then asserts it added exactly one login count, with `want`.
async fn one<F: Future<Output = ()>>(c: &Captured, want: &[&str], step: F) {
    let before = (count(c, LOGINS, want), count(c, LOGINS, &[]));
    step.await;
    let after = (count(c, LOGINS, want), count(c, LOGINS, &[]));
    assert!(
        (after.0 - before.0 - 1.0).abs() < f64::EPSILON,
        "{want:?}: {:#?}",
        c.points(LOGINS)
    );
    assert!(
        (after.1 - before.1 - 1.0).abs() < f64::EPSILON,
        "{want:?}: exactly one count"
    );
}

#[tokio::test]
async fn every_login_exit_is_one_count_under_its_outcome() {
    let c = capture();
    let w = World::start().await;

    // Started, then completed.
    let mut b = w.browser();
    let mut callback = String::new();
    one(c, &["step=login", "outcome=started"], async {
        callback = b.start_login("/login").await;
    })
    .await;
    one(c, &["step=callback", "outcome=completed"], async {
        assert_eq!(b.get(&callback).await.status, 303);
    })
    .await;
    // A replay: the attempt is gone.
    one(
        c,
        &["step=callback", "outcome=refused", "reason=unknown_attempt"],
        async {
            assert_eq!(b.get(&callback).await.status, 400);
        },
    )
    .await;
    // The provider's error: never its text.
    let mut b = w.browser();
    let callback = b.start_login("/login").await;
    one(
        c,
        &["step=callback", "outcome=refused", "reason=provider"],
        async {
            let page = b
                .get(&format!("{callback}&error=access_denied-Kp22marker"))
                .await;
            assert_eq!(page.status, 400);
        },
    )
    .await;
    // No code.
    let mut b = w.browser();
    let callback = b.start_login("/login").await;
    one(
        c,
        &["step=callback", "outcome=refused", "reason=no_code"],
        async {
            assert_eq!(
                b.get(&callback.replace("code=", "nocode=")).await.status,
                400
            );
        },
    )
    .await;
    // A token that fails a check.
    w.behave(|b| b.claims = json!({ "iss": "http://elsewhere" }));
    let mut b = w.browser();
    let callback = b.start_login("/login").await;
    one(
        c,
        &["step=callback", "outcome=refused", "reason=rejected"],
        async {
            assert_eq!(b.get(&callback).await.status, 400);
        },
    )
    .await;
    // The keys can't be fetched.
    let w = World::start().await;
    w.dex.keys_fail.store(true, Ordering::SeqCst);
    let mut b = w.browser();
    let callback = b.start_login("/login").await;
    one(
        c,
        &["step=callback", "outcome=refused", "reason=unavailable"],
        async {
            assert_eq!(b.get(&callback).await.status, 503);
        },
    )
    .await;

    // No dex error text, state, code or path anywhere in a label.
    for (_, attrs) in c.points(LOGINS).iter().chain(&c.points(DURATION)) {
        for a in attrs {
            for leaked in ["Kp22marker", "access_denied", "state=", "?"] {
                assert!(!a.contains(leaked), "{a}");
            }
        }
    }
}

#[tokio::test]
async fn a_full_store_is_busy_at_login_and_at_the_callback() {
    let c = capture();
    let w = World::start_with(
        Options {
            max_sessions: 1,
            ..Options::default()
        },
        |_| {},
    )
    .await;
    assert_eq!(w.browser().get("/login").await.status, 303);
    one(c, &["step=login", "outcome=busy"], async {
        assert_eq!(w.browser().get("/login").await.status, 503);
    })
    .await;

    // The callback's new id finds the last place taken (as in `login.rs`).
    use tower_sessions::cookie::time::{Duration as Ttl, OffsetDateTime};
    use tower_sessions::session::{Id, Record};
    let once = Arc::new(AtomicBool::new(false));
    let taken = once.clone();
    let store = voidforge_web::store::BoundedStore::new(1).after_delete(move |records| {
        if !taken.swap(true, Ordering::SeqCst) {
            let other = Record {
                id: Id::default(),
                data: HashMap::new(),
                expiry_date: OffsetDateTime::now_utc() + Ttl::minutes(10),
            };
            records.insert(other.id, other);
        }
    });
    let w = World::start_with(
        Options {
            store: Some(store),
            ..Options::default()
        },
        |_| {},
    )
    .await;
    let mut b = w.browser();
    let callback = b.start_login("/login").await;
    one(c, &["step=callback", "outcome=busy"], async {
        assert_eq!(b.get(&callback).await.status, 503);
    })
    .await;
}

#[tokio::test]
async fn a_login_past_its_expiry_is_a_session_expired_count() {
    let c = capture();
    let w = World::start().await;
    w.behave(|b| b.claims = json!({ "exp": now() + 1 }));
    let mut b = w.browser();
    assert_eq!(b.login().await.status, 303);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    one(c, &["step=page", "outcome=session_expired"], async {
        assert_eq!(b.get("/").await.status, 200);
    })
    .await;
}

#[tokio::test]
async fn every_web_response_is_one_observation_by_route_template() {
    let c = capture();
    let w = World::start().await;
    let mut b = w.browser();
    let before = count(c, DURATION, &[]);
    b.get("/planets/123456?secret=x").await;
    assert_eq!(b.get("/nope/abc").await.status, 404);
    assert!((count(c, DURATION, &[]) - before - 2.0).abs() < f64::EPSILON);
    assert!(
        count(
            c,
            DURATION,
            &["http.route=/planets/{id}", "http.request.method=GET"]
        ) >= 1.0
    );
    for (_, attrs) in c.points(DURATION) {
        let route = attrs.iter().find(|a| a.starts_with("http.route="));
        if attrs.contains(&"http.response.status_code=404".to_owned()) {
            assert_eq!(route, None, "no route matched: {attrs:?}");
        }
        for a in &attrs {
            for leaked in ["secret", "123456", "nope", "abc"] {
                assert!(!a.contains(leaked), "{a}");
            }
        }
    }
}
