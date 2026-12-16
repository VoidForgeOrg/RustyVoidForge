//! QA's F1 on c1c168c (D-082): a restart's catch-up is start-up, not "behind". An event came due
//! while serve was down for a minute; the host's first turn catches it up at once, as it does
//! before the API serves a read, and world behind reads 0, holding no minute-long peak. Its own
//! binary: the gauges are on the process's global meter.

mod common;

use std::time::Duration;

use common::{EPOCH, GatedLog, PATIENCE, clock_at};
use voidforge_core::command::{Action, Command};
use voidforge_core::quantity::MS_PER_HOUR;
use voidforge_core::state::BuildingKind;
use voidforge_store::log::MemoryLog;
use voidforge_store::replay::{self, Step};
use voidforge_telemetry::testing::capture;
use voidforge_testkit::{ALICE, WorldBuilder, v0_rules};

fn value(name: &str) -> Option<f64> {
    capture().points(name).first().map(|(v, _)| *v)
}

#[tokio::test]
async fn a_restart_s_catch_up_is_not_behind() {
    capture();
    // A world with a drill under way: its completion is queued.
    let mut b = WorldBuilder::new();
    let home = b.player(ALICE);
    let mut world = b.build();
    let drill = Command {
        player: ALICE,
        action: Action::BuildBuilding {
            planet: home,
            kind: BuildingKind::Drill,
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
    log.release(16);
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
    // The catch-up turn: the construction completes and the queue moves on.
    let caught_up = tokio::time::timeout(PATIENCE, async {
        while handle.read().world.queue().first().map(|e| e.at_ms) == Some(due)
            || value("voidforge.host.turn.running") != Some(0.0)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(caught_up.is_ok(), "the host caught up");
    assert_eq!(
        value("voidforge.host.world.behind"),
        Some(0.0),
        "the minute down is start-up, not behind: no peak held"
    );
    assert_eq!(clock_now(&clock), EPOCH + due + 60_000, "no time passed");
    drop(handle);
    task.join().unwrap();
}

fn clock_now(clock: &voidforge_host::ManualClock) -> i64 {
    use voidforge_host::Clock as _;
    clock.now_unix_ms()
}
