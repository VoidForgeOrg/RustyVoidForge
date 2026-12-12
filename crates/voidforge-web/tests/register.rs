//! The registration page (P6.4, D-074; phase6-ux §1, §2, §4): the form, every answer of `POST
//! /register` and the web's own states, what the form keeps (§4.3), and the one-shot lines.
//! Through the API stand-in, so each answer is staged exactly.

mod common;

use axum::http::StatusCode;
use common::{Browser, Options, Page, Reply, World};
use serde_json::{Value, json};

const INVITE: &str = "inv-Kq3x9";
const PASSWORD: &str = "pässwörd 8+&=%";

fn fields(invite: &str) -> Vec<(&'static str, String)> {
    vec![
        ("invite", invite.to_owned()),
        ("username", "  Carol_9 ".to_owned()),
        ("email", "carol@example.com".to_owned()),
        ("password", PASSWORD.to_owned()),
    ]
}

async fn submit(b: &mut Browser, form: &[(&'static str, String)]) -> Page {
    let req = b.http.post(format!("{}/register", b.web)).form(form);
    b.send(req).await
}

fn created() -> Reply {
    Reply::json(StatusCode::CREATED, &json!({ "username": "Carol_9" }))
}

/// The `value` of the input named `name`, or None when it has none.
fn value_of(page: &str, name: &str) -> Option<String> {
    let at = page.find(&format!(r#"name="{name}""#))?;
    let end = at + page[at..].find('>')?;
    let tag = &page[at..end];
    let v = tag.find(r#"value=""#)? + 7;
    Some(tag[v..v + tag[v..].find('"')?].to_owned())
}

fn has(page: &str, s: &str) {
    assert!(page.contains(s), "missing {s:?} in {page}");
}

fn lacks(page: &str, s: &str) {
    assert!(!page.contains(s), "unexpected {s:?} in {page}");
}

#[tokio::test]
async fn the_empty_form_has_section_2_s_fields_in_order() {
    let w = World::start().await;
    let mut b = w.browser();
    let page = b.get("/register").await;
    assert_eq!(page.status, 200);
    let p = &page.body;
    has(p, "<title>Register – Voidforge</title>");
    has(p, "<h1>Register</h1>");
    has(
        p,
        "Voidforge is in a closed pre-alpha, so you need an invite to register.",
    );
    has(p, r#"<form method="post" action="/register">"#);
    let order = ["invite", "username", "email", "password"].map(|n| {
        p.find(&format!(r#"name="{n}""#))
            .unwrap_or_else(|| panic!("{n}: {p}"))
    });
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{p}");
    has(
        p,
        r#"<input id="invite" name="invite" type="text" required autocomplete="off" spellcheck="false" value="">"#,
    );
    has(
        p,
        r#"<input id="username" name="username" type="text" required autocomplete="nickname" spellcheck="false" maxlength="20" value="">"#,
    );
    has(
        p,
        r#"<input id="email" name="email" type="email" required autocomplete="username" value="">"#,
    );
    has(
        p,
        r#"<input id="password" name="password" type="password" required autocomplete="new-password">"#,
    );
    for (id, label) in [
        ("invite", "Invite code"),
        ("username", "Username"),
        ("email", "Email address"),
        ("password", "Password"),
    ] {
        has(p, &format!(r#"<label for="{id}">{label}</label>"#));
    }
    for help in [
        "From your invite. An invite link fills it in.",
        "Your name in Voidforge: 3 to 20 letters, digits, - or _, starting with a letter. It can&#39;t be changed later.",
        "You&#39;ll log in with it. Voidforge doesn&#39;t send email, so nothing is checked: type it carefully.",
        "At least 8 characters. There&#39;s no password reset yet, so keep it somewhere safe.",
    ] {
        has(p, &help.replace("&#39;", "'"));
    }
    has(p, r#"<button type="submit">Register</button>"#);
    has(p, r#"Already registered? <a href="/login">Log in</a>."#);
    has(p, r#"<a href="/">Back to Voidforge</a>"#);
    lacks(p, "Logged in as");
    lacks(p, "Fast test rules");
    assert!(b.cookie.is_none(), "a logged-out GET makes no session");
    assert!(w.api.requests_to("/register").is_empty());
}

#[tokio::test]
async fn the_invite_link_fills_the_invite_and_nothing_else() {
    let w = World::start().await;
    let mut b = w.browser();
    let page = b
        .get("/register?username=mallory&invite=inv%2BA%20b&password=x")
        .await;
    assert_eq!(page.status, 200);
    assert_eq!(value_of(&page.body, "invite").as_deref(), Some("inv+A b"));
    assert_eq!(value_of(&page.body, "username").as_deref(), Some(""));
    assert_eq!(value_of(&page.body, "password"), None);
    let empty = b.get("/register?invite=").await;
    assert_eq!(value_of(&empty.body, "invite").as_deref(), Some(""));
    // Escaped as an attribute: the invite can't close the tag.
    let hostile = b.get("/register?invite=%22%3E%3Cscript%3E").await;
    lacks(&hostile.body, "<script>");
    has(&hostile.body, r#"value="&quot;&gt;&lt;script&gt;""#);
    assert!(
        w.api.requests_to("/register").is_empty(),
        "GET checks nothing"
    );
}

#[tokio::test]
async fn the_fast_rules_line_shows_under_v0_fast() {
    let w = World::start().await;
    *w.api.rules.lock().unwrap() = Reply::json(StatusCode::OK, &common::rules_view("v0-fast"));
    let page = w.browser().get("/register").await;
    has(&page.body, "Fast test rules:");
}

#[tokio::test]
async fn the_api_gets_exactly_what_was_typed() {
    let w = World::start().await;
    w.api.reply("/register", created());
    let mut b = w.browser();
    let page = submit(&mut b, &fields(INVITE)).await;
    assert_eq!((page.status, page.location.as_deref()), (303, Some("/")));
    let sent = w.api.requests_to("/register");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "POST");
    assert_eq!(sent[0].authorization, None, "public: no token");
    let body: Value = serde_json::from_str(&sent[0].body).unwrap();
    assert_eq!(
        body,
        json!({
            "invite": INVITE, "username": "  Carol_9 ",
            "email": "carol@example.com", "password": PASSWORD,
        })
    );
}

#[tokio::test]
async fn a_missing_field_is_sent_empty_for_the_api_to_decide() {
    let w = World::start().await;
    w.api
        .reply("/register", Reply::error(400, "invalid_password"));
    let mut b = w.browser();
    let page = submit(&mut b, &[("invite", INVITE.to_owned())]).await;
    assert_eq!(page.status, 400);
    let body: Value = serde_json::from_str(&w.api.requests_to("/register")[0].body).unwrap();
    assert_eq!(
        body,
        json!({ "invite": INVITE, "username": "", "email": "", "password": "" })
    );
}

#[tokio::test]
async fn a_good_registration_goes_to_home_which_says_so_once() {
    let w = World::start().await;
    w.api.reply("/register", created());
    let mut b = w.browser();
    let page = submit(&mut b, &fields(INVITE)).await;
    assert_eq!((page.status, page.location.as_deref()), (303, Some("/")));
    let home = b.get("/").await;
    assert_eq!(home.status, 200);
    has(
        &home.body,
        "<strong>Your account is ready. Log in with your email address and password.</strong>",
    );
    has(&home.body, r#"<a href="/login">Log in</a>"#);
    lacks(&b.get("/").await.body, "Your account is ready");
    // Nothing in a URL sets it (D-060).
    lacks(
        &w.browser().get("/?registered").await.body,
        "Your account is ready",
    );
}

#[tokio::test]
async fn with_the_store_full_a_registration_still_goes_home_without_the_line() {
    let w = World::start_with(
        Options {
            max_sessions: 1,
            ..Options::default()
        },
        |_| {},
    )
    .await;
    let mut alice = w.browser();
    assert_eq!(alice.login().await.status, 303);
    w.api.reply("/register", created());
    let mut b = w.browser();
    let page = submit(&mut b, &fields(INVITE)).await;
    assert_eq!((page.status, page.location.as_deref()), (303, Some("/")));
    assert!(b.cookie.is_none());
    assert_eq!(w.api.requests_to("/register").len(), 1);
}

/// One staged answer: the page's status, its line and code, and §4.3's kept fields.
struct Case {
    reply: Reply,
    status: u16,
    line: &'static str,
    code: Option<&'static str>,
    keeps_invite: bool,
    retry_after: Option<&'static str>,
}

fn refusal(status: u16, code: &'static str, line: &'static str) -> Case {
    Case {
        reply: Reply::error(status, code),
        status,
        line,
        code: Some(code),
        keeps_invite: code != "invalid_invite",
        retry_after: None,
    }
}

#[tokio::test]
async fn every_answer_has_its_status_its_line_and_keeps_the_right_fields() {
    let mut cases = vec![
        refusal(
            403,
            "invalid_invite",
            "That invite code isn't right. Check it against your invite, or open the invite link again.",
        ),
        refusal(
            409,
            "username_taken",
            "That username is taken. Choose another.",
        ),
        refusal(
            400,
            "invalid_username",
            "Choose a username of 3 to 20 letters, digits, - or _, starting with a letter.",
        ),
        refusal(
            400,
            "invalid_email",
            "Enter an email address, like name@example.com. Addresses with accented letters or other non-ASCII characters aren't accepted yet.",
        ),
        refusal(
            400,
            "invalid_password",
            "Choose a password of at least 8 characters and at most 72 bytes. Most letters and digits are 1 byte each; accented letters, symbols and emoji are 2 to 4.",
        ),
        refusal(
            400,
            "malformed_body",
            "The game didn't understand that registration. This is a bug in the web client, not something you did; please report it.",
        ),
        refusal(
            503,
            "registration_closed",
            "Registration is closed, so your account wasn't created. Trying again won't change that.",
        ),
        refusal(
            500,
            "internal",
            "Something went wrong, so your account may or may not have been created. Try logging in first; if that doesn't work, register again.",
        ),
        refusal(
            503,
            "unavailable",
            "Registration couldn't finish this time, and this attempt didn't create an account. Try again in a moment with the same details. If you pressed Register twice, the first press may have worked: try logging in first.",
        ),
        refusal(
            429,
            "rate_limited",
            "Too many people are registering right now. Try again in a moment; your account wasn't created.",
        ),
        Case {
            reply: Reply::error(503, "unavailable").header("retry-after", "60"),
            retry_after: Some("60"),
            ..refusal(
                503,
                "unavailable",
                "Registration couldn't finish this time, and this attempt didn't create an account. Try again in 60 seconds with the same details. If you pressed Register twice, the first press may have worked: try logging in first.",
            )
        },
        Case {
            reply: Reply::error(503, "unavailable").header("retry-after", "61"),
            retry_after: Some("60"),
            ..refusal(
                503,
                "unavailable",
                "Registration couldn't finish this time, and this attempt didn't create an account. Try again in 60 seconds with the same details. If you pressed Register twice, the first press may have worked: try logging in first.",
            )
        },
        Case {
            reply: Reply::error(429, "rate_limited").header("retry-after", "45"),
            retry_after: Some("45"),
            ..refusal(
                429,
                "rate_limited",
                "Too many people are registering right now. Try again in 45 seconds; your account wasn't created.",
            )
        },
        Case {
            reply: Reply::error(429, "rate_limited").header("retry-after", "2"),
            retry_after: Some("2"),
            ..refusal(
                429,
                "rate_limited",
                "Too many people are registering right now. Try again in a moment; your account wasn't created.",
            )
        },
    ];
    // The web's own states (§4.4): a status /register never sends, a success other than 201, a
    // code it doesn't send, and an unreadable body.
    let unexpected = "The game server answered something unexpected, so your account may or may not have been created. Try logging in first; if that doesn't work, register again. This is a bug; please report it.";
    for reply in [
        Reply::raw(StatusCode::IM_A_TEAPOT, ""),
        Reply::json(StatusCode::OK, &json!({ "username": "Carol_9" })),
        Reply::error(503, "busy"),
        Reply::error(400, "invalid_query"),
        Reply::raw(StatusCode::CREATED, "nope"),
        Reply::raw(StatusCode::FORBIDDEN, "nope"),
        Reply::raw(StatusCode::FOUND, "").header("location", "/elsewhere"),
    ] {
        cases.push(Case {
            reply,
            status: 502,
            line: unexpected,
            code: None,
            keeps_invite: true,
            retry_after: None,
        });
    }

    let w = World::start().await;
    for case in cases {
        w.api.reply("/register", case.reply.clone());
        let b = w.browser();
        let req = b
            .http
            .post(format!("{}/register", b.web))
            .form(&fields(INVITE));
        let r = req.send().await.unwrap();
        let status = r.status().as_u16();
        let retry_after = r
            .headers()
            .get("retry-after")
            .map(|v| v.to_str().unwrap().to_owned());
        let cookie = r.headers().get("set-cookie").cloned();
        let p = r.text().await.unwrap();
        let what = format!("{:?} {}", case.code, case.line);
        assert_eq!(status, case.status, "{what}");
        assert_eq!(retry_after.as_deref(), case.retry_after, "{what}");
        has(&p, "<h1>Register</h1>");
        let line = maud::html! { (case.line) }.into_string();
        match case.code {
            Some("email_taken") => unreachable!(),
            Some(code) => has(
                &p,
                &format!("<p><strong>{line}</strong> (<code>{code}</code>)</p>"),
            ),
            None => has(&p, &format!("<p><strong>{line}</strong></p>")),
        }
        // The line sits between the intro and the form (§2.1).
        let (intro, at, form) = (
            p.find("closed pre-alpha").unwrap(),
            p.find(&line).unwrap(),
            p.find("<form").unwrap(),
        );
        assert!(intro < at && at < form, "{what}");
        let invite = if case.keeps_invite { INVITE } else { "" };
        assert_eq!(value_of(&p, "invite").as_deref(), Some(invite), "{what}");
        assert_eq!(
            value_of(&p, "username").as_deref(),
            Some("  Carol_9 "),
            "{what}"
        );
        assert_eq!(
            value_of(&p, "email").as_deref(),
            Some("carol@example.com"),
            "{what}"
        );
        assert_eq!(value_of(&p, "password"), None, "{what}");
        lacks(&p, "pässwörd");
        lacks(&p, "for the logs");
        if !case.keeps_invite {
            lacks(&p, INVITE);
        }
        assert_eq!(cookie, None, "a refusal keeps nothing in a session: {what}");
    }
}

#[tokio::test]
async fn email_taken_links_log_in() {
    let w = World::start().await;
    w.api.reply("/register", Reply::error(409, "email_taken"));
    let mut b = w.browser();
    let page = submit(&mut b, &fields(INVITE)).await;
    assert_eq!(page.status, 409);
    has(
        &page.body,
        r#"<p><strong>That email address already has an account. If it&#39;s yours, <a href="/login">log in</a> instead.</strong> (<code>email_taken</code>)</p>"#
            .replace("&#39;", "'")
            .as_str(),
    );
    assert_eq!(value_of(&page.body, "invite").as_deref(), Some(INVITE));
}

#[tokio::test]
async fn an_api_that_can_t_be_reached_is_502_and_says_nothing_was_created() {
    let closed = {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap()
    };
    let w = World::start_with(
        Options {
            api_url: Some(format!("http://{closed}")),
            ..Options::default()
        },
        |_| {},
    )
    .await;
    let mut b = w.browser();
    let page = submit(&mut b, &fields(INVITE)).await;
    assert_eq!(page.status, 502);
    has(
        &page.body,
        &maud::html! { strong { "Can't reach the game server, so your account wasn't created. Try again in a moment." } }
            .into_string(),
    );
    assert_eq!(value_of(&page.body, "invite").as_deref(), Some(INVITE));
    assert_eq!(value_of(&page.body, "password"), None);
}

#[tokio::test]
async fn an_api_that_doesn_t_answer_in_time_may_have_created_it() {
    let w = World::start_with(
        Options {
            api_timeout: std::time::Duration::from_millis(300),
            ..Options::default()
        },
        |_| {},
    )
    .await;
    w.api.reply("/register", created().delay(1_000));
    let mut b = w.browser();
    let page = submit(&mut b, &fields(INVITE)).await;
    assert_eq!(page.status, 502);
    has(
        &page.body,
        &maud::html! { strong { "The game server didn't answer in time, so your account may or may not have been created. Try logging in first; if that doesn't work, register again." } }
            .into_string(),
    );
    assert_eq!(
        value_of(&page.body, "username").as_deref(),
        Some("  Carol_9 ")
    );
}

#[tokio::test]
async fn a_logged_in_visitor_is_sent_home_and_nothing_is_sent() {
    let w = World::start().await;
    w.api.reply("/register", created());
    let mut b = w.browser();
    assert_eq!(b.login().await.status, 303);
    for post in [false, true] {
        let page = if post {
            submit(&mut b, &fields(INVITE)).await
        } else {
            b.get("/register?invite=x").await
        };
        assert_eq!((page.status, page.location.as_deref()), (303, Some("/")));
        let home = b.get("/").await;
        has(
            &home.body,
            &maud::html! { strong { "You're already logged in. To register another account, log out first." } }
                .into_string(),
        );
        has(&home.body, "Logged in as <strong>alice</strong>");
    }
    assert!(w.api.requests_to("/register").is_empty());
}

#[tokio::test]
async fn a_form_past_the_limit_is_refused_before_any_call() {
    let w = World::start().await;
    w.api.reply("/register", created());
    let mut b = w.browser();
    let big = "a".repeat(voidforge_web::routes::MAX_REGISTER_FORM_BYTES);
    let page = submit(&mut b, &[("invite", big)]).await;
    assert_eq!(page.status, 413);
    assert!(w.api.requests_to("/register").is_empty());
}
