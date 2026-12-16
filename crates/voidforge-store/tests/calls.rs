//! P7.6c (D-083): the database calls in spans, and the pools in metrics, captured in memory at
//! production's filter (`testing::capture`, [`voidforge_telemetry::Quieting`]). An append is
//! acquire, begin, one insert span for its rows and a commit; a fenced commit is an outcome, not
//! an error; a failed statement says its kind and SQLSTATE, never its message; the gauges read
//! while the only connection is held; waiting is a held peak; a timed-out acquire is counted; a
//! dropped pool's series go; no planted value reaches a span or a line.
//!
//! `#[ignore]`: runs in the database stage, like `database.rs`. nextest runs each test in its own
//! process, so each sees its own metrics.

use std::sync::Arc;
use std::time::{Duration, Instant};

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use voidforge_core::command::{Action, Command, Rejection};
use voidforge_core::state::{FleetId, PlayerId};
use voidforge_store::MIGRATOR;
use voidforge_store::accounts::{AccountError, AccountStore as _, PgAccounts};
use voidforge_store::fence::WriteFence;
use voidforge_store::log::{
    IdempotencyKey, LogError, LogRecord, LogStore as _, Outcome, Payload, PgLog, RecordKind,
};
use voidforge_store::pool::PoolName;
use voidforge_store::snapshot::EngineBuild;
use voidforge_store::usernames::{Login, PgUsernames, UsernameStore as _};
use voidforge_telemetry::testing::{SpanData, Status, capture};

/// A UUIDv7 player, as the server draws them.
const PLAYER: PlayerId = PlayerId(0x0189_0a5d_ac96_774b_bcce_b302_0999_8057);

fn record(seq: i64, key: Option<&str>, player: Option<PlayerId>, build: &str) -> LogRecord {
    LogRecord {
        seq,
        kind: RecordKind::Command,
        game_time: 0,
        wall_time_ms: 1_800_000_000_000,
        player,
        idempotency_key: key.map(|k| IdempotencyKey::new(k).unwrap()),
        payload: player.map_or(Payload::Empty, |player| {
            Payload::Command(Command {
                player,
                action: Action::RecallFleet { fleet: FleetId(1) },
            })
        }),
        outcome: Outcome::Rejected(Rejection::UnknownFleet),
        events: Vec::new(),
        rules_version: 1,
        engine_build: EngineBuild::new(build).unwrap(),
    }
}

/// A pool of one connection on the test's database.
async fn one(pool: &PgPool, timeout: Duration) -> PgPool {
    PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(timeout)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap()
}

/// The spans of the trace `parent` started, once `parent` has ended.
fn spans_under(parent: tracing::Span) -> Vec<SpanData> {
    let id = voidforge_telemetry::trace_id(&parent).expect("a sampled trace");
    drop(parent);
    capture().trace(&id)
}

fn named<'a>(spans: &'a [SpanData], name: &str) -> Vec<&'a SpanData> {
    spans.iter().filter(|s| s.name == name).collect()
}

fn one_named<'a>(spans: &'a [SpanData], name: &str) -> &'a SpanData {
    let found = named(spans, name);
    assert_eq!(
        found.len(),
        1,
        "{name}: {:?}",
        spans.iter().map(|s| &s.name).collect::<Vec<_>>()
    );
    found[0]
}

fn attr(span: &SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}

/// R1's never-values bar, on every store span: only the closed set of keys.
fn only_known_keys(spans: &[SpanData]) {
    const KNOWN: &[&str] = &[
        "operation",
        "db.system.name",
        "db.operation.name",
        "db.collection.name",
        "db.client.connection.pool.name",
        "db.response.status_code",
        "statements",
        "outcome",
        "error.type",
        // tracing-opentelemetry's own, on every span.
        "busy_ns",
        "idle_ns",
        "thread.id",
        "thread.name",
        "level",
        "target",
    ];
    for s in spans.iter().filter(|s| s.name.starts_with("store.")) {
        for kv in &s.attributes {
            assert!(
                KNOWN.contains(&kv.key.as_str()),
                "{}: {} = {}",
                s.name,
                kv.key,
                kv.value
            );
        }
    }
}

/// The span's start and end, for ordering.
fn interval(span: &SpanData) -> (std::time::SystemTime, std::time::SystemTime) {
    (span.start_time, span.end_time)
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn an_append_is_an_acquire_a_begin_one_insert_and_a_commit(pool: PgPool) {
    capture();
    let mut log = PgLog::new(pool.clone());
    let parent = tracing::info_span!("test.append");
    let records = [
        record(1, Some("k1"), Some(PLAYER), "0.1.0+calls"),
        record(2, Some("k2"), Some(PLAYER), "0.1.0+calls"),
        record(3, None, None, "0.1.0+calls"),
    ];
    tracing::Instrument::instrument(log.append(&records), parent.clone())
        .await
        .unwrap();
    let spans = spans_under(parent);
    only_known_keys(&spans);
    let parent_id = one_named(&spans, "test.append").span_context.span_id();
    let acquire = one_named(&spans, "store.acquire");
    let begin = one_named(&spans, "store.begin");
    let insert = one_named(&spans, "store.insert");
    let commit = one_named(&spans, "store.commit");
    for s in [acquire, begin, insert, commit] {
        assert_eq!(
            s.parent_span_id, parent_id,
            "{} is the call's child",
            s.name
        );
        assert_eq!(
            attr(s, "operation").as_deref(),
            Some("append"),
            "{}",
            s.name
        );
        assert_eq!(attr(s, "db.system.name").as_deref(), Some("postgresql"));
        assert_eq!(s.status, Status::Unset, "{}", s.name);
    }
    // In order, and apart: BEGIN is not in the acquire's time (R1's bar 2).
    assert!(interval(acquire).1 <= interval(begin).0);
    assert!(interval(begin).1 <= interval(insert).0);
    assert!(interval(insert).1 <= interval(commit).0);
    assert_eq!(attr(begin, "db.operation.name").as_deref(), Some("BEGIN"));
    // One insert span for the batch, with its count: not one per row.
    assert_eq!(attr(insert, "statements").as_deref(), Some("3"));
    assert_eq!(attr(insert, "db.operation.name").as_deref(), Some("INSERT"));
    assert_eq!(
        attr(insert, "db.collection.name").as_deref(),
        Some("log_records")
    );
    assert_eq!(attr(commit, "db.operation.name").as_deref(), Some("COMMIT"));
    assert_eq!(attr(commit, "outcome").as_deref(), Some("committed"));
    // An unnamed pool: spans, no pool name.
    assert_eq!(attr(acquire, "db.client.connection.pool.name"), None);
}

/// The append is one transaction: its rows are all there or none is, and no other connection
/// sees a part of it before the commit.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn an_append_is_one_transaction(pool: PgPool) {
    let mut log = PgLog::new(pool.clone());
    // The second row breaks a check, so the first is rolled back with it.
    let broken = [
        record(1, Some("k1"), Some(PLAYER), "0.1.0+calls"),
        record(2, Some("k2"), None, "0.1.0+calls"),
    ];
    assert!(matches!(
        log.append(&broken).await,
        Err(LogError::Database(_))
    ));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM log_records")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0, "none of a failed append's rows is written");
    let started = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
         AND state = 'idle in transaction'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(started, 0, "no transaction left open");
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_fenced_commit_rolls_back_as_an_outcome_not_an_error(pool: PgPool) {
    capture();
    let single = one(&pool, Duration::from_secs(30)).await;
    let fence = WriteFence::new();
    let mut log = PgLog::new(single.clone()).fenced(fence.clone());
    // The only connection held: the append enters the fence, then waits for it.
    let held = single.acquire().await.unwrap();
    let parent = tracing::info_span!("test.fenced");
    let id = voidforge_telemetry::trace_id(&parent).unwrap();
    let append = tokio::spawn(tracing::Instrument::instrument(
        async move { log.append(&[record(1, None, None, "0.1.0+calls")]).await },
        parent,
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;
    fence.close_now();
    drop(held);
    let appended = append.await.unwrap();
    assert!(matches!(appended, Err(LogError::Fenced(_))), "{appended:?}");
    let spans = capture().trace(&id);
    only_known_keys(&spans);
    let commit = one_named(&spans, "store.commit");
    assert_eq!(attr(commit, "outcome").as_deref(), Some("fenced"));
    assert_eq!(
        attr(commit, "db.operation.name").as_deref(),
        Some("ROLLBACK")
    );
    assert_eq!(attr(commit, "error.type"), None);
    assert_eq!(
        commit.status,
        Status::Unset,
        "a fenced commit is not an error"
    );
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM log_records")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_failed_statement_says_its_kind_and_sqlstate_never_its_message(pool: PgPool) {
    capture();
    let mut log = PgLog::new(pool.clone());
    let parent = tracing::info_span!("test.failed");
    let id = voidforge_telemetry::trace_id(&parent).unwrap();
    // A key without a player breaks log_records_key_needs_player.
    let failed = tracing::Instrument::instrument(
        log.append(&[record(1, Some("k1"), None, "0.1.0+calls")]),
        parent,
    )
    .await;
    assert!(matches!(failed, Err(LogError::Database(_))), "{failed:?}");
    let spans = capture().trace(&id);
    only_known_keys(&spans);
    let insert = one_named(&spans, "store.insert");
    assert_eq!(attr(insert, "error.type").as_deref(), Some("database"));
    assert_eq!(
        attr(insert, "db.response.status_code").as_deref(),
        Some("23514")
    );
    assert!(
        matches!(&insert.status, Status::Error { description } if description.is_empty()),
        "an error with no message: {:?}",
        insert.status
    );
    assert!(
        named(&spans, "store.commit").is_empty(),
        "no commit after it"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn an_account_lookup_says_found_created_and_has_its_calls_as_children(pool: PgPool) {
    capture();
    let accounts = PgAccounts::new(pool.clone());
    for expected in ["created", "found"] {
        let parent = tracing::info_span!("test.lookup");
        let id = voidforge_telemetry::trace_id(&parent).unwrap();
        tracing::Instrument::instrument(
            accounts.lookup_or_create("https://issuer.test", "subject-1", PLAYER),
            parent,
        )
        .await
        .unwrap();
        let spans = capture().trace(&id);
        only_known_keys(&spans);
        let lookup = one_named(&spans, "store.account_lookup");
        assert_eq!(attr(lookup, "outcome").as_deref(), Some(expected));
        let lookup_id = lookup.span_context.span_id();
        let selects = named(&spans, "store.select");
        assert!(!selects.is_empty());
        for s in spans
            .iter()
            .filter(|s| s.name.starts_with("store.") && s.name != lookup.name)
        {
            assert_eq!(s.parent_span_id, lookup_id, "{} under the lookup", s.name);
        }
        let inserts = named(&spans, "store.insert");
        assert_eq!(inserts.len(), usize::from(expected == "created"));
    }
}

/// The gauges are read while the pool's only connection is held: the callbacks take no lock the
/// pool's users take and do no I/O, so the read returns at once (R1's callback bar).
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn the_gauges_read_at_once_while_the_only_connection_is_held(pool: PgPool) {
    let captured = capture();
    let single = one(&pool, Duration::from_secs(30)).await;
    let accounts = Arc::new(PgAccounts::new(single.clone()).metered());
    let held = single.acquire().await.unwrap();
    // A lookup waits for the held connection.
    let waiting = {
        let accounts = accounts.clone();
        tokio::spawn(async move {
            accounts
                .lookup_or_create("https://issuer.test", "subject-1", PLAYER)
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The read on another thread, bounded: a callback that blocked would hang it.
    let read = std::thread::spawn(move || {
        let started = Instant::now();
        let count = captured.points("db.client.connection.count");
        let max = captured.points("db.client.connection.max");
        let waiting = captured.points("voidforge.db.pool.waiting");
        (started.elapsed(), count, max, waiting)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !read.is_finished() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    if !read.is_finished() {
        // Release everything first, so a blocked callback ends and the test fails rather than
        // hangs.
        drop(held);
        let _ = waiting.await;
        // Not a join: the connection goes back to the pool on this runtime's thread.
        for _ in 0..500 {
            if read.is_finished() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("a gauge read blocked while the only connection was held");
    }
    let (took, count, max, waiting_now) = read.join().unwrap();
    assert!(took < Duration::from_secs(1), "{took:?}");
    let pool_label = "db.client.connection.pool.name=accounts".to_owned();
    let state = |s: &str| {
        count
            .iter()
            .find(|(_, a)| {
                a.contains(&pool_label) && a.contains(&format!("db.client.connection.state={s}"))
            })
            .map(|(v, _)| *v)
    };
    assert_eq!(state("used"), Some(1.0), "{count:?}");
    assert_eq!(state("idle"), Some(0.0), "{count:?}");
    assert_eq!(max, vec![(1.0, vec![pool_label.clone()])]);
    assert_eq!(waiting_now, vec![(1.0, vec![pool_label.clone()])]);
    drop(held);
    waiting.await.unwrap().unwrap();
    // Nobody waits now, but the peak is held (D-082's pattern): a 10 s scrape still sees it.
    assert_eq!(
        captured.points("voidforge.db.pool.waiting"),
        vec![(1.0, vec![pool_label.clone()])]
    );
    // The wait was recorded, with no error.
    let waits = captured.points("db.client.connection.wait_time");
    assert!(
        waits
            .iter()
            .any(|(n, a)| *n >= 1.0 && a == &vec![pool_label.clone()]),
        "{waits:?}"
    );
    // Dropped, the pool's series go.
    drop(accounts);
    for name in [
        "db.client.connection.count",
        "db.client.connection.max",
        "voidforge.db.pool.waiting",
    ] {
        assert!(captured.points(name).is_empty(), "{name} after the drop");
    }
}

/// A timed-out acquire: in the histogram with `error.type=pool_timeout`, counted, and its span an
/// error. The histogram's top bound is above sqlx's 30 s default timeout.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_timed_out_acquire_is_counted_and_marked(pool: PgPool) {
    let captured = capture();
    let single = one(&pool, Duration::from_millis(300)).await;
    let accounts = PgAccounts::new(single.clone()).metered();
    let held = single.acquire().await.unwrap();
    let parent = tracing::info_span!("test.timeout");
    let id = voidforge_telemetry::trace_id(&parent).unwrap();
    let failed = tracing::Instrument::instrument(
        accounts.lookup_or_create("https://issuer.test", "subject-1", PLAYER),
        parent,
    )
    .await;
    assert!(
        matches!(failed, Err(AccountError::Database(_))),
        "{failed:?}"
    );
    drop(held);
    let spans = capture().trace(&id);
    let acquire = one_named(&spans, "store.acquire");
    assert_eq!(attr(acquire, "error.type").as_deref(), Some("pool_timeout"));
    assert!(matches!(acquire.status, Status::Error { .. }));
    assert_eq!(
        attr(one_named(&spans, "store.account_lookup"), "error.type").as_deref(),
        Some("database")
    );
    let labels = |kv: &[&str]| kv.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        captured.points("db.client.connection.timeouts"),
        vec![(1.0, labels(&["db.client.connection.pool.name=accounts"]))]
    );
    let waits = captured.points("db.client.connection.wait_time");
    assert!(
        waits.contains(&(
            1.0,
            labels(&[
                "db.client.connection.pool.name=accounts",
                "error.type=pool_timeout"
            ])
        )),
        "{waits:?}"
    );
    let bounds = &captured.buckets("db.client.connection.wait_time")[0].0;
    assert_eq!(bounds[bounds.len() - 2..], [30.0, 60.0], "{bounds:?}");
    // 30 s, sqlx's default timeout, lands in (30, 60], not the overflow.
    assert!(bounds.iter().any(|b| *b > 30.0));
}

/// R1's never-values probe, at production's filter: the subject, issuer, username, an email, an
/// idempotency key and a string written in the row are planted where Postgres's own failure
/// quotes them back ("Failing row contains (…)"). None of them is in any span or line captured;
/// sqlx's error, which the code holds, does carry them, so the probe is not vacuous.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn no_planted_value_reaches_a_span_or_a_line(pool: PgPool) {
    const ISSUER: &str = "https://planted-issuer.test";
    const SUBJECT: &str = "planted-subject-5be2";
    const EMAIL: &str = "planted.email@example.test";
    const KEY: &str = "planted-idempotency-key-77c1";
    const BUILD: &str = "planted-row-string-0d4e";
    let captured = capture();
    let mut held_errors = Vec::new();

    // The log: a key without a player breaks a check, and the failing row quotes it all.
    let mut log = PgLog::new(pool.clone()).metered(PoolName::Log);
    match log.append(&[record(1, Some(KEY), None, BUILD)]).await {
        Err(LogError::Database(e)) => held_errors.push(format!("{e:?}")),
        other => panic!("{other:?}"),
    }
    // Accounts: a version-4 player ID breaks the check.
    let accounts = PgAccounts::new(pool.clone()).metered();
    let v4 = PlayerId(0x9b2f_1c4e_8d3a_4f6b_9e1c_2a7d_5b8c_0f13);
    assert!(matches!(
        accounts.lookup_or_create(ISSUER, SUBJECT, v4).await,
        Err(AccountError::Database(_))
    ));
    let accounts_error = sqlx::query(
        "INSERT INTO accounts (player_id, issuer, subject) VALUES ($1::text::uuid, $2, $3)",
    )
    .bind("9b2f1c4e-8d3a-4f6b-9e1c-2a7d5b8c0f13")
    .bind(ISSUER)
    .bind(SUBJECT)
    .execute(&pool)
    .await
    .unwrap_err();
    held_errors.push(format!("{accounts_error:?}"));
    // Usernames: an email is not a username.
    let usernames = PgUsernames::new(pool.clone()).metered();
    let login = Login {
        issuer: ISSUER.to_owned(),
        subject: SUBJECT.to_owned(),
        dex_user_id: "01890a5d-ac96-774b-bcce-b30209998057".to_owned(),
    };
    assert!(usernames.reserve(&login, EMAIL).await.is_err());

    for planted in [ISSUER, SUBJECT, KEY, BUILD] {
        assert!(
            held_errors.iter().any(|e| e.contains(planted)),
            "the control: sqlx's error quotes {planted}: {held_errors:?}"
        );
    }
    let spans = captured.spans();
    assert!(spans.iter().any(|s| s.name == "store.insert"));
    for planted in [ISSUER, SUBJECT, EMAIL, KEY, BUILD] {
        for s in &spans {
            for kv in &s.attributes {
                assert!(
                    !kv.value.to_string().contains(planted),
                    "{planted} in {} {}",
                    s.name,
                    kv.key
                );
            }
            assert!(!format!("{:?}", s.status).contains(planted));
            assert!(!s.events.iter().any(|e| format!("{e:?}").contains(planted)));
        }
        for line in captured.events() {
            assert!(!line.contains(planted), "{planted} in a line: {line}");
        }
    }
    // Nor is any of sqlx's own events exported (the statements, at DEBUG, never were; the rule
    // also drops its INFO and WARN lines but two, D-083).
    assert!(
        !captured
            .events()
            .iter()
            .any(|l| l.contains(" sqlx::query") || l.contains(" sqlx_core::pool::inner")),
        "{:?}",
        captured.events()
    );
}

/// Waiting is a starved pool's sign (D-083): callers handed a connection at once, here 30
/// lookups, 4 at a time, on a pool of 4 with every connection open and idle, are never counted,
/// so the held peak reads 0. Counting every caller from entry read 4 (slice 69's first run).
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_quick_pool_reads_no_waiting(pool: PgPool) {
    let captured = capture();
    let four = PgPoolOptions::new()
        .max_connections(4)
        .min_connections(4)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let accounts = Arc::new(PgAccounts::new(four.clone()).metered());
    // The four connections open and idle before the lookups.
    let deadline = Instant::now() + Duration::from_secs(10);
    while four.num_idle() < 4 {
        assert!(Instant::now() < deadline, "the pool never opened its 4");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for round in 0..30 {
        let mut lookups = Vec::new();
        for (i, &player) in PLAYER_FOR.iter().enumerate() {
            let accounts = accounts.clone();
            lookups.push(tokio::spawn(async move {
                accounts
                    .lookup_or_create(
                        "https://issuer.test",
                        &format!("s{}", (round * 4 + i) % 4),
                        player,
                    )
                    .await
            }));
        }
        for l in lookups {
            l.await.unwrap().unwrap();
        }
    }
    let label = "db.client.connection.pool.name=accounts".to_owned();
    assert_eq!(
        captured.points("voidforge.db.pool.waiting"),
        vec![(0.0, vec![label])]
    );
}

/// A caller that finds a connection idle at entry can still go without one: here the idle
/// connection fails its check (its backend was terminated) and the caller opens another, through
/// a relay that delays Postgres's replies 30 ms, so the open takes over [`WAITING_AFTER`] and
/// counts (RULING-2). An entry gate (`num_idle() == 0`, the first build) never counted this caller,
/// nor QA's race where another caller takes the idle connection first (`proof/qa/qa_race.rs`).
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_caller_whose_idle_connection_fails_its_check_counts_while_it_opens_another(
    pool: PgPool,
) {
    let captured = capture();
    let options = (*pool.connect_options()).clone();
    let relay = delaying_relay(
        format!("{}:{}", options.get_host(), options.get_port()),
        Duration::from_millis(30),
    )
    .await;
    let single = voidforge_store::timing::pool_options()
        .max_connections(1)
        .connect_with(options.host("127.0.0.1").port(relay))
        .await
        .unwrap();
    // Opened, and the account created, through an unnamed pool, which counts nothing.
    PgAccounts::new(single.clone())
        .lookup_or_create("https://issuer.test", "subject-1", PLAYER)
        .await
        .unwrap();
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&single)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while single.num_idle() == 0 {
        assert!(Instant::now() < deadline, "the connection never went idle");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Its backend ended from outside, so the idle connection fails its check.
    let ended: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
        .bind(backend)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(ended);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let alive: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE pid = $1")
            .bind(backend)
            .fetch_one(&pool)
            .await
            .unwrap();
        if alive == 0 {
            break;
        }
        assert!(Instant::now() < deadline, "the backend never ended");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        single.num_idle(),
        1,
        "the caller must find the connection idle at entry"
    );
    let accounts = PgAccounts::new(single.clone()).metered();
    accounts
        .lookup_or_create("https://issuer.test", "subject-1", PLAYER)
        .await
        .unwrap();
    let label = "db.client.connection.pool.name=accounts".to_owned();
    assert_eq!(
        captured.points("voidforge.db.pool.waiting"),
        vec![(1.0, vec![label])],
        "the caller that opened a new connection after a failed check was not counted"
    );
}

/// Our check of an idle connection (one round trip, `check_idle`) is not waiting: the caller holds
/// the connection. A relay delays Postgres's replies by 30 ms, so the check takes longer than
/// [`WAITING_AFTER`]; counting it (no hold) reads 1 here.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn the_idle_check_is_not_waiting(pool: PgPool) {
    let captured = capture();
    let options = (*pool.connect_options()).clone();
    let relay = delaying_relay(
        format!("{}:{}", options.get_host(), options.get_port()),
        Duration::from_millis(30),
    )
    .await;
    let single = voidforge_store::timing::pool_options()
        .max_connections(1)
        .connect_with(options.host("127.0.0.1").port(relay))
        .await
        .unwrap();
    // Opened, and the account created, through an unnamed pool, which counts nothing.
    PgAccounts::new(single.clone())
        .lookup_or_create("https://issuer.test", "subject-1", PLAYER)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while single.num_idle() == 0 {
        assert!(Instant::now() < deadline, "the connection never went idle");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let accounts = PgAccounts::new(single.clone()).metered();
    let lookup = tracing::info_span!("lookup");
    tracing::Instrument::instrument(
        accounts.lookup_or_create("https://issuer.test", "subject-1", PLAYER),
        lookup.clone(),
    )
    .await
    .unwrap();
    // The check ran, and took longer than the threshold.
    let spans = spans_under(lookup);
    let acquire = one_named(&spans, "store.acquire");
    let (start, end) = interval(acquire);
    let took = end.duration_since(start).unwrap();
    assert!(
        took >= Duration::from_millis(25),
        "the idle check was not slow: {took:?}"
    );
    let label = "db.client.connection.pool.name=accounts".to_owned();
    assert_eq!(
        captured.points("voidforge.db.pool.waiting"),
        vec![(0.0, vec![label])],
        "the idle check ({took:?}) counted as waiting"
    );
}

/// A TCP relay to `upstream` on a free local port, holding each reply from Postgres `delay`.
async fn delaying_relay(upstream: String, delay: Duration) -> u16 {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let server = tokio::net::TcpStream::connect(&upstream).await.unwrap();
            let (mut client_read, mut client_write) = client.into_split();
            let (mut server_read, mut server_write) = server.into_split();
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut client_read, &mut server_write).await;
                let _ = server_write.shutdown().await;
            });
            tokio::spawn(async move {
                let mut buffer = vec![0; 64 * 1024];
                while let Ok(read) = server_read.read(&mut buffer).await {
                    if read == 0 {
                        break;
                    }
                    tokio::time::sleep(delay).await;
                    if client_write.write_all(&buffer[..read]).await.is_err() {
                        break;
                    }
                }
                // Postgres closed: so does the relay, as a dropped connection would.
                let _ = client_write.shutdown().await;
            });
        }
    });
    port
}

/// Four UUIDv7 players.
const PLAYER_FOR: [PlayerId; 4] = [
    PlayerId(0x0189_0a5d_ac96_774b_bcce_b302_0999_8001),
    PlayerId(0x0189_0a5d_ac96_774b_bcce_b302_0999_8002),
    PlayerId(0x0189_0a5d_ac96_774b_bcce_b302_0999_8003),
    PlayerId(0x0189_0a5d_ac96_774b_bcce_b302_0999_8004),
];
