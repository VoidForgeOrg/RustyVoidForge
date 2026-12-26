//! serve's verifier's reads (P7.6e, D-085; R1's §3 and A6): one read snapshot per interval,
//! read-only, never the universe's lock, bounded to its interval, and the classification of
//! intervals by build.

use std::path::Path;
use std::time::Duration;

use sqlx::PgPool;
use voidforge_core::state::World;
use voidforge_store::golden::{Files, fixture};
use voidforge_store::log::{
    LogRecord, LogStore as _, PgLog, ReadSnapshot, SnapshotRow, replay_pool,
};
use voidforge_store::snapshot::{self, Expected};
use voidforge_store::{MIGRATOR, SERVE_LOCK_KEY, replay, verify};
use voidforge_testkit::v0_rules;

fn golden() -> Files {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/whole-loop");
    let read = |f: &str| std::fs::read(dir.join(f)).unwrap();
    Files {
        start: read("start.vfsnap"),
        records: read("records.jsonl"),
        manifest: read("manifest.json"),
    }
}

/// The whole-loop golden's start and records, and the World after each record.
fn universe() -> (World, Vec<LogRecord>, Vec<World>) {
    let files = golden();
    let rules = v0_rules();
    let build = fixture();
    let start = snapshot::decode(
        &files.start,
        &Expected {
            rules_version: rules.version,
            rules_hash: &rules.hash,
            engine_build: &build,
        },
    )
    .unwrap()
    .world;
    let records = files.records().unwrap();
    let mut world = start.clone();
    let mut worlds = Vec::new();
    for r in &records {
        replay::replay_record(&mut world, r, &rules, &build).unwrap();
        worlds.push(world.clone());
    }
    (start, records, worlds)
}

fn row(seq: i64, world: &World) -> SnapshotRow {
    SnapshotRow::new(
        seq,
        &snapshot::encode(world, &fixture(), &v0_rules().hash).unwrap(),
    )
}

fn url(pool: &PgPool) -> String {
    let base = std::env::var("DATABASE_URL").expect("the database stage sets DATABASE_URL");
    let db = pool.connect_options().get_database().unwrap().to_owned();
    format!("{}/{db}", base.rsplit_once('/').unwrap().0)
}

/// The golden written to Postgres: snapshot 0, then its records in groups of `every`, with a
/// snapshot after each group. Returns the snapshot seqs.
async fn written(pool: &PgPool, every: usize) -> Vec<i64> {
    let (start, records, worlds) = universe();
    let mut log = PgLog::new(pool.clone());
    log.write_snapshot(&row(0, &start)).await.unwrap();
    let mut seqs = vec![0];
    for (i, group) in records.chunks(every).enumerate() {
        log.append(group).await.unwrap();
        let last = group.last().unwrap().seq;
        log.write_snapshot(&row(last, &worlds[i * every + group.len() - 1]))
            .await
            .unwrap();
        seqs.push(last);
    }
    seqs
}

fn pool_for(pool: &PgPool) -> voidforge_store::pool::Pool {
    replay_pool(&url(pool), Duration::from_secs(30)).unwrap()
}

/// The bounded read: `(after, upto]` only, in Postgres.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn records_between_reads_only_its_interval(pool: PgPool) {
    let seqs = written(&pool, 4).await;
    let mut log = PgLog::new(pool.clone());
    let got = log.records_between(seqs[1], seqs[2]).await.unwrap();
    assert_eq!(got.first().map(|r| r.seq), Some(seqs[1] + 1));
    assert_eq!(got.last().map(|r| r.seq), Some(seqs[2]));
    assert_eq!(got.len(), usize::try_from(seqs[2] - seqs[1]).unwrap());
}

/// A6: a read snapshot sees one moment. A snapshot and records written after it began, by
/// another session, are not in it. (A plain BEGIN, READ COMMITTED, sees them: the mutant.)
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_read_snapshot_sees_one_moment(pool: PgPool) {
    let (start, records, worlds) = universe();
    let mut log = PgLog::new(pool.clone());
    log.write_snapshot(&row(0, &start)).await.unwrap();
    log.append(&records[..4]).await.unwrap();
    let replay = pool_for(&pool);
    let mut read = ReadSnapshot::begin(&replay).await.unwrap();
    let before = read.snapshot_index().await.unwrap().len();
    log.append(&records[4..8]).await.unwrap();
    log.write_snapshot(&row(8, &worlds[7])).await.unwrap();
    assert_eq!(
        read.last().await.unwrap().map(|(seq, _)| seq),
        Some(4),
        "the head as it was"
    );
    assert_eq!(
        read.snapshot_index().await.unwrap().len(),
        before,
        "no new snapshot"
    );
    read.finish().await;
}

/// §3: read-only by construction, the session and the transaction.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn the_verifier_s_reads_are_read_only(pool: PgPool) {
    let replay = pool_for(&pool);
    let mut read = ReadSnapshot::begin(&replay).await.unwrap();
    assert_eq!(
        read.is_read_only().await.unwrap(),
        (true, true),
        "the transaction and the session"
    );
    read.finish().await;
}

/// §3: never the lock. The verifier reads while another session holds the universe's advisory
/// lock, and the lock stays that session's.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn the_verifier_reads_beside_the_held_lock(pool: PgPool) {
    let seqs = written(&pool, 4).await;
    let mut holder = pool.acquire().await.unwrap();
    let taken: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(SERVE_LOCK_KEY)
        .fetch_one(&mut *holder)
        .await
        .unwrap();
    assert!(taken);
    let replay = pool_for(&pool);
    let mut read = ReadSnapshot::begin(&replay).await.unwrap();
    let loaded = verify::load(&mut read, Some(seqs[1]), Some(seqs[2]))
        .await
        .unwrap();
    read.finish().await;
    verify::check(loaded, &v0_rules(), &fixture()).unwrap();
    let still: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND granted AND pid = pg_backend_pid()",
    )
    .fetch_one(&mut *holder)
    .await
    .unwrap();
    assert_eq!(still, 1, "the holder still holds it");
}

/// A6 under live writes: while a writer appends and snapshots, every closed interval the
/// verifier reads verifies; it never reads a divergence that isn't there.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn intervals_read_under_live_writes_always_verify(pool: PgPool) {
    let (start, records, worlds) = universe();
    let mut log = PgLog::new(pool.clone());
    log.write_snapshot(&row(0, &start)).await.unwrap();
    let writer = tokio::spawn(async move {
        for (i, r) in records.iter().enumerate() {
            log.append(std::slice::from_ref(r)).await.unwrap();
            if i % 3 == 2 {
                log.write_snapshot(&row(r.seq, &worlds[i])).await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    });
    let replay = pool_for(&pool);
    let build = fixture();
    let mut runs = 0;
    while runs < 200 {
        let mut read = ReadSnapshot::begin(&replay).await.unwrap();
        let intervals = read.intervals(build.as_str(), 0).await.unwrap();
        let Some(&(from, to, other)) = intervals.last() else {
            read.finish().await;
            tokio::task::yield_now().await;
            continue;
        };
        assert_eq!(other, 0);
        let loaded = verify::load(&mut read, Some(from), Some(to)).await.unwrap();
        read.finish().await;
        verify::check(loaded, &v0_rules(), &build)
            .unwrap_or_else(|e| panic!("run {runs}: ({from}, {to}] {e}"));
        runs += 1;
    }
    writer.await.unwrap();
}

/// A3: each closed interval with how many of its records another build wrote; the newest
/// snapshot closes none.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn intervals_are_classified_by_build(pool: PgPool) {
    let seqs = written(&pool, 4).await;
    sqlx::query("UPDATE log_records SET engine_build = '0.0.9+other' WHERE seq = $1")
        .bind(seqs[1])
        .execute(&pool)
        .await
        .unwrap();
    let mut read = ReadSnapshot::begin(&pool_for(&pool)).await.unwrap();
    let intervals = read.intervals(fixture().as_str(), 0).await.unwrap();
    assert_eq!(intervals.len(), seqs.len() - 1);
    assert_eq!(intervals[0], (0, seqs[1], 1), "one record of another build");
    assert!(intervals[1..].iter().all(|i| i.2 == 0));
    let later = read
        .intervals(fixture().as_str(), seqs[1] + 1)
        .await
        .unwrap();
    assert_eq!(
        later.first().map(|i| i.0),
        Some(seqs[2]),
        "from a lower bound"
    );
    read.finish().await;
}

/// RULING-2: a record of the interval that doesn't decode is, for serve's verifier, a finding
/// (`diverged`, `malformed`, at its seq); `load`, the tool's reading, keeps it an input error.
#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn a_record_that_doesnt_decode_is_malformed_for_the_verifier_only(pool: PgPool) {
    let seqs = written(&pool, 4).await;
    let bad = seqs[1] - 1;
    sqlx::query("UPDATE log_records SET outcome = '{\"shape\": \"wrong\"}'::jsonb WHERE seq = $1")
        .bind(bad)
        .execute(&pool)
        .await
        .unwrap();
    let replay = pool_for(&pool);
    let mut read = ReadSnapshot::begin(&replay).await.unwrap();
    let Err(strict) = verify::load_with(
        &mut read,
        Some(0),
        Some(seqs[1]),
        verify::corrupt_is_malformed,
    )
    .await
    else {
        panic!("a finding, not a load");
    };
    let finding = strict.finding().expect("diverged, not an input error");
    assert_eq!((finding.seq, finding.what), (Some(bad), "malformed"));
    assert!(matches!(strict, verify::VerifyError::Diverged(_)));
    assert!(!finding.found.contains("wrong"), "no stored content");
    let lenient = verify::load(&mut read, Some(0), Some(seqs[1])).await.err();
    assert!(
        matches!(lenient, Some(verify::VerifyError::Input(_))),
        "{lenient:?}"
    );
    read.finish().await;
}
