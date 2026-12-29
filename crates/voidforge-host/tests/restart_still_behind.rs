//! QA's F1 on c1c168c, RULING-3 (D-082): a restart's catch-up that is still running once reads
//! are served is behind, counted from that moment. The catch-up's append is held; the API starts
//! serving; 5 s pass; world behind reads 5 s (not the minute down plus 5 s), live, and holds
//! that peak once released. Its own process (nextest
//! runs each test in one, D-101): the gauges are on the process's global meter.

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
async fn a_restart_s_catch_up_still_running_is_behind_from_the_start() {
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
    // The catch-up turn waits in its append, and the API starts serving reads.
    log.entered(1).await;
    assert_eq!(
        value("voidforge.host.world.behind"),
        None,
        "start-up: absent"
    );
    handle.serving();
    assert_eq!(
        value("voidforge.host.world.behind"),
        Some(0.0),
        "from serving"
    );
    clock.set(EPOCH + due + 65_000);
    assert_eq!(
        value("voidforge.host.world.behind"),
        Some(5_000.0),
        "still catching up 5 s after serving began: behind by 5 s, live"
    );
    log.release(16);
    let done = tokio::time::timeout(PATIENCE, async {
        while handle.read().world.queue().first().map(|e| e.at_ms) == Some(due)
            || value("voidforge.host.turn.running") != Some(0.0)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(done.is_ok(), "the host caught up");
    assert_eq!(
        value("voidforge.host.world.behind"),
        Some(5_000.0),
        "the peak held is the 5 s since serving began"
    );
    drop(handle);
    task.join().unwrap();
}
