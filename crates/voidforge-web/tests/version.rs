//! `GET /version` (P7.1, D-076): the web's own identity, public, JSON and never cached, with the
//! same shape as the server's. It reads no session and calls nothing.

use crate::common;

use common::{WEB_VERSION, World};
use serde_json::{Value, json};

#[tokio::test]
async fn the_version_is_public_exact_and_touches_nothing() {
    let w = World::start().await;
    let calls = w.api.requests.lock().unwrap().len();
    let want = json!({
        "service": "voidforge-web",
        "build": "sentinel-w.3",
        "commit": "7777777777777777777777777777777777777777",
        "release": "rel-web",
    });
    // Logged out, and logged in: the same answer.
    let mut b = w.browser();
    assert_eq!(b.get("/version").await.status, 200);
    assert_eq!(b.login().await.status, 303);
    for cookie in [None, b.cookie.clone()] {
        let mut req = reqwest::Client::new().get(format!("{}/version", w.web));
        if let Some(c) = &cookie {
            req = req.header("cookie", c);
        }
        let r = req.send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], "application/json");
        assert_eq!(r.headers()["cache-control"], "no-store");
        assert!(r.headers().get("set-cookie").is_none(), "no session");
        let body: Value = r.json().await.unwrap();
        assert_eq!(body, want, "{cookie:?}");
    }
    // Only the login's own calls reached the API; /version made none.
    let after: Vec<String> = w.api.requests.lock().unwrap()[calls..]
        .iter()
        .map(|r| r.uri.clone())
        .collect();
    assert!(!after.iter().any(|u| u.contains("version")), "{after:?}");
    assert_eq!(WEB_VERSION.service_version(), "rel-web");
}

#[test]
fn an_unset_release_is_null_and_present() {
    let unset = voidforge_telemetry::Version::with_release(
        "voidforge-web",
        voidforge_telemetry::BUILD,
        None,
    )
    .unwrap();
    let body: Value = serde_json::from_slice(&voidforge_web::routes::version_body(&unset)).unwrap();
    assert_eq!(
        body,
        json!({
            "service": "voidforge-web",
            "build": voidforge_telemetry::BUILD.build,
            "commit": voidforge_telemetry::BUILD.commit,
            "release": null,
        })
    );
}
