//! QA's F1 on c1c168c, R2 on f1399d7 and RULING-3 (D-082): start-up is not behind, however long.
//! An event came due while serve was down for a minute; the host's catch-up turn is held in its
//! append for 40 s, longer than the peak window, before the API serves reads. Throughout,
//! world behind is absent; once reads are served it reads 0, holding no peak. Its own process
//! (nextest runs each test in one, D-101): the gauges are on the process's global meter.

use crate::common;

use std::time::Duration;
use voidforge_testkit::v0;

use common::{EPOCH, GatedLog, PATIENCE, clock_at};
use voidforge_core::command::{Action, Command};
use voidforge_core::quantity::MS_PER_HOUR;
use voidforge_store::log::MemoryLog;
use voidforge_store::replay::{self, Step};
use voidforge_telemetry::testing::capture;
use voidforge_testkit::{ALICE, WorldBuilder, v0_rules};

fn value(name: &str) -> Option<f64> {
    capture().points(name).first().map(|(v, _)| *v)
}

#[tokio::test]
async fn a_long_catch_up_before_serving_leaves_no_peak() {
    capture();
    // A world with a drill under way: its completion is queued.
    let mut b = WorldBuilder::new();
    let home = b.player(ALICE);
    let mut world = b.build();
    let drill = Command {
        player: ALICE,
        action: Action::BuildBuilding {
            planet: home,
            kind: v0::DRILL,
        },
    };
    replay::step(&mut world, &Step::Command(&drill), MS_PER_HOUR, &v0_rules()).unwrap();
    let due = world
        .queue()
        .first()
        .map(|e| e.at_ms)
        .expect("a construction is queued");
    // serve was down for a minute after the construction came due.
    let clock = clock_at(due + 60_000);
    let log = GatedLog::closed(MemoryLog::new());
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
    // The catch-up turn waits in its append, the listener not yet bound, for 40 s.
    log.entered(1).await;
    assert_eq!(
        value("voidforge.host.world.behind"),
        None,
        "start-up: absent"
    );
    clock.set(EPOCH + due + 100_000);
    assert_eq!(
        value("voidforge.host.world.behind"),
        None,
        "40 s on: still start-up"
    );
    log.release(16);
    let caught_up = tokio::time::timeout(PATIENCE, async {
        while handle.read().world.queue().first().map(|e| e.at_ms) == Some(due)
            || value("voidforge.host.turn.running") != Some(0.0)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(caught_up.is_ok(), "the host caught up");
    // The API serves reads now.
    handle.serving();
    assert_eq!(
        value("voidforge.host.world.behind"),
        Some(0.0),
        "the minute down and the 40 s catch-up are start-up: no peak held"
    );
    clock.set(EPOCH + due + 105_000);
    assert_eq!(value("voidforge.host.world.behind"), Some(0.0), "nor later");
    drop(handle);
    task.join().unwrap();
}
