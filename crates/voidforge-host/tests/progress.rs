//! P7.6b (D-082): a turn held in the database shows live. While the key lookup waits, the world
//! falls behind and the turn's age grows, both read by the exporter without waiting for the turn;
//! once it's released, the turn's age clears, the peak stays, and the turn's whole time (lookup
//! included) is one observation. Its own process (nextest
//! runs each test in one, D-101): the gauges are on the process's global meter.

use crate::common;

use std::time::Duration;
use voidforge_testkit::v0;

use common::{EPOCH, GatedLog, PATIENCE, clock_at};
use voidforge_core::command::{Action, Command};
use voidforge_core::quantity::MS_PER_HOUR;
use voidforge_store::log::{IdempotencyKey, MemoryLog};
use voidforge_telemetry::testing::capture;
use voidforge_testkit::{ALICE, WorldBuilder, v0_rules};

fn value(name: &str) -> Option<f64> {
    capture().points(name).first().map(|(v, _)| *v)
}

/// The turn histogram's (count, sum).
fn turns() -> (u64, f64) {
    capture()
        .histograms("voidforge.host.turn.duration")
        .first()
        .copied()
        .unwrap_or((0, 0.0))
}

#[tokio::test]
async fn a_turn_held_in_the_database_shows_while_it_lasts() {
    const HELD: Duration = Duration::from_millis(300);
    capture();
    let mut b = WorldBuilder::new();
    let home = b.player(ALICE);
    let world = b.build();
    let drill = move || Command {
        player: ALICE,
        action: Action::BuildBuilding {
            planet: home,
            kind: v0::DRILL,
        },
    };
    let log = GatedLog::closed(MemoryLog::new()).gated_key_lookups();
    log.release(16);
    let clock = clock_at(MS_PER_HOUR);
    let (handle, task) = voidforge_host::spawn(
        world,
        v0_rules(),
        {
            let log = log.clone();
            move || log
        },
        clock.clone(),
        common::config(),
    )
    .unwrap();
    // Serving reads: present, and nothing is due.
    handle.serving();
    assert_eq!(value("voidforge.host.world.behind"), Some(0.0));
    assert_eq!(value("voidforge.host.turn.running"), Some(0.0));

    // A drill queues its completion; then a keyed command holds the next turn in its lookup.
    tokio::time::timeout(PATIENCE, handle.submit(drill()))
        .await
        .unwrap()
        .unwrap();
    let due = handle
        .read()
        .world
        .queue()
        .first()
        .map(|e| e.at_ms)
        .unwrap();
    // The drill's turn is observed after its reply (the histogram is recorded once the turn
    // returns), so wait for that state before counting: CI read the count too early once.
    let observed = tokio::time::timeout(PATIENCE, async {
        while turns().0 < 1 || value("voidforge.host.turn.running") != Some(0.0) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(observed.is_ok(), "the drill's turn is observed");
    let (before, _) = turns();
    assert_eq!(before, 1, "one turn so far: the drill's");
    let held = tokio::spawn({
        let h = handle.clone();
        async move {
            h.submit_with_key(drill(), IdempotencyKey::new("p76b-held").unwrap())
                .await
        }
    });
    log.lookups_entered(1).await;
    let started = MS_PER_HOUR;
    // Time passes the queued entry by 5 s while the lookup waits.
    clock.set(EPOCH + due + 5_000);
    assert_eq!(
        value("voidforge.host.world.behind"),
        Some(5_000.0),
        "the world falls behind live, before the turn returns"
    );
    #[allow(clippy::cast_precision_loss)]
    let age = (due + 5_000 - started) as f64 / 1000.0;
    assert_eq!(
        value("voidforge.host.turn.running"),
        Some(age),
        "the turn's age grows live"
    );
    tokio::time::sleep(HELD).await;
    assert_eq!(turns().0, before, "no turn observation while it is held");

    log.release_lookups(1);
    tokio::time::timeout(PATIENCE, held)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ended = tokio::time::timeout(PATIENCE, async {
        while value("voidforge.host.turn.running") != Some(0.0) || turns().0 == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        ended.is_ok(),
        "the turn's age clears and its time is observed"
    );
    let (count, sum) = turns();
    assert_eq!(count, before + 1, "one observation for the held turn");
    assert!(
        sum >= HELD.as_secs_f64(),
        "the observation includes the held lookup: {sum} s"
    );
    // Caught up, but the peak is kept for the next collections (G3.4).
    assert_eq!(value("voidforge.host.world.behind"), Some(5_000.0));
    // Past its hold (the slots of the last 20 to 30 s), the peak is let go; the drill's next
    // entry, if any, is far off.
    let next = handle.read().world.queue().first().map(|e| e.at_ms);
    let later = due + 5_000 + 40_000;
    assert!(
        next.is_none_or(|n| n > later),
        "nothing due by then: {next:?}"
    );
    clock.set(EPOCH + later);
    assert_eq!(value("voidforge.host.world.behind"), Some(0.0));

    drop(handle);
    task.join().unwrap();
    assert_eq!(
        value("voidforge.host.turn.running"),
        Some(0.0),
        "shutdown leaves no turn running"
    );
}
