//! P7.4 (D5, D6, D-079): the store reports its own timings, the acquire apart from the call.
//! `#[ignore]`: runs in the database stage, like `database.rs`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::PgPool;
use voidforge_core::state::PlayerId;
use voidforge_store::MIGRATOR;
use voidforge_store::accounts::{AccountStore as _, PgAccounts};
use voidforge_store::timing::{Observe, Wait};

type Seen = Arc<Mutex<Vec<(Wait, &'static str, Duration)>>>;

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs Postgres: just db-test"]
async fn an_account_lookup_reports_its_acquire_and_its_call(pool: PgPool) {
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let seen: Seen = Arc::default();
    let sink = seen.clone();
    let accounts = PgAccounts::new(one.clone()).observed(Observe(Arc::new(
        move |wait, operation, elapsed| sink.lock().unwrap().push((wait, operation, elapsed)),
    )));
    let held = one.acquire().await.unwrap();
    let lookup = tokio::spawn(async move {
        accounts
            .lookup_or_create(
                "https://issuer.test",
                "p74-subject",
                PlayerId(0x0193_0000_0000_7000_8000_0000_0000_0001),
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    drop(held);
    lookup.await.unwrap().unwrap();
    let seen = seen.lock().unwrap().clone();
    let acquire = seen
        .iter()
        .find(|(w, o, _)| *w == Wait::Acquire && *o == "account_lookup")
        .unwrap_or_else(|| panic!("{seen:?}"));
    let call = seen
        .iter()
        .find(|(w, o, _)| *w == Wait::Call && *o == "account_lookup")
        .unwrap_or_else(|| panic!("{seen:?}"));
    assert!(acquire.2 >= Duration::from_millis(350), "{seen:?}");
    assert!(
        call.2 >= acquire.2,
        "the call includes its acquire: {seen:?}"
    );
}
