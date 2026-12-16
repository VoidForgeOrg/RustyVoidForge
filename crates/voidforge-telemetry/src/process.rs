//! Process CPU and its cgroup's CPU throttling (P7.6b, G3.2, D-082), read from Linux's files at
//! each metrics collection, on the exporter's thread.
//!
//! | Metric | Type, unit | Scope |
//! |---|---|---|
//! | `process.cpu.time` | counter, `s`, `cpu.mode` | this process, all its threads, exited ones included (`/proc/self/stat`) |
//! | `voidforge.process.cpu.periods` | counter, `{period}` | the process's cgroup: CFS periods with a quota |
//! | `voidforge.process.cpu.throttled.periods` | counter, `{period}` | the cgroup: periods in which it was throttled |
//! | `voidforge.process.cpu.throttled.time` | counter, `s` | the cgroup: time it was held off the CPU |
//! | `voidforge.process.cpu.limit` | gauge, `{cpu}` | the cgroup's quota in CPUs; absent without one |
//!
//! The cgroup's are the whole cgroup's: in a container, the container (serve alone); in a systemd
//! scope, the scope; in a developer's terminal, that terminal's scope, which usually has no `cpu`
//! controller and so no throttling figures at all. A cgroup can be older than the process, so its
//! counters aren't born with it: rate() them, never D-081's birth form. Their one label is
//! `cgroup.version` (`1` or `2`); never a path.
//!
//! Anything unreadable (not Linux, no `/proc`, no `cpu` controller, a malformed file) is not
//! observed: the series is absent, never a healthy 0. Nothing here is needed to serve. `unsafe`
//! is forbidden, so there's no `getrusage`: a native Mac process exports none of these.

use std::fs;
use std::path::{Path, PathBuf};

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Meter, ObservableCounter, ObservableGauge};

/// `AT_CLKTCK` in the auxiliary vector: the unit of `/proc`'s CPU times.
const AT_CLKTCK: u64 = 17;

/// The clock ticks per second `/proc` counts CPU time in (`sysconf(_SC_CLK_TCK)`, without the
/// `unsafe`): the kernel hands it to every process in its auxiliary vector, readable as
/// `/proc/self/auxv`, native-endian word pairs.
pub(crate) fn clock_ticks(proc_root: &Path) -> Option<u64> {
    const WORD: usize = size_of::<usize>();
    let auxv = fs::read(proc_root.join("self/auxv")).ok()?;
    let (pairs, _) = auxv.as_chunks::<{ 2 * WORD }>();
    pairs.iter().find_map(|pair| {
        let word = |b: &[u8]| -> Option<u64> {
            let mut w = [0u8; 8];
            if cfg!(target_endian = "little") {
                w[..WORD].copy_from_slice(b);
                Some(u64::from_le_bytes(w))
            } else {
                w[8 - WORD..].copy_from_slice(b);
                Some(u64::from_be_bytes(w))
            }
        };
        let (key, value) = (word(&pair[..WORD])?, word(&pair[WORD..])?);
        (key == AT_CLKTCK && value > 0).then_some(value)
    })
}

/// This process's CPU time in seconds, (user, system): `/proc/self/stat`'s `utime` and `stime`,
/// the sum over all its threads, those that exited included. (`/proc/self/schedstat` is the main
/// thread's alone: the first build read 0.0002 CPUs for a serve under load.)
pub(crate) fn cpu_seconds(proc_root: &Path) -> Option<(f64, f64)> {
    let ticks = clock_ticks(proc_root)?;
    let text = fs::read_to_string(proc_root.join("self/stat")).ok()?;
    // The command name is in parentheses and may hold spaces: count fields after the last ')'.
    // Field 3 (state) is the first there, so field n is at n − 3: utime 14, stime 15.
    let fields: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
    let (user, system): (u64, u64) = (fields.get(11)?.parse().ok()?, fields.get(12)?.parse().ok()?);
    #[allow(clippy::cast_precision_loss)] // ticks far below 2^52
    Some((user as f64 / ticks as f64, system as f64 / ticks as f64))
}

/// The process's cgroup's CPU figures.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CgroupCpu {
    /// 1 or 2.
    pub(crate) version: u8,
    pub(crate) periods: u64,
    pub(crate) throttled_periods: u64,
    pub(crate) throttled_s: f64,
    /// The quota in CPUs, or None for none (`max`, or -1 in v1).
    pub(crate) limit: Option<f64>,
}

/// Reads the process's cgroup's CPU figures: `proc_root` is `/proc`, `cgroup_root` is
/// `/sys/fs/cgroup`. None if there's no cgroup with a `cpu` controller to read.
pub(crate) fn cgroup_cpu(proc_root: &Path, cgroup_root: &Path) -> Option<CgroupCpu> {
    let own = fs::read_to_string(proc_root.join("self/cgroup")).ok()?;
    // v2: one line, "0::<path>". A container with its own cgroup namespace sees "0::/".
    if let Some(path) = own.lines().find_map(|l| l.strip_prefix("0::"))
        && let Some(cpu) = v2(&dir_or_root(cgroup_root, path))
    {
        return Some(cpu);
    }
    // v1: "<id>:<controllers>:<path>", the line whose controllers include cpu.
    let (controllers, path) = own.lines().find_map(|l| {
        let mut parts = l.splitn(3, ':');
        let (_, controllers, path) = (parts.next()?, parts.next()?, parts.next()?);
        controllers
            .split(',')
            .any(|c| c == "cpu")
            .then(|| (controllers.to_owned(), path.to_owned()))
    })?;
    v1(&dir_or_root(&cgroup_root.join(controllers), &path))
}

/// The cgroup's directory, or the hierarchy's root if that isn't mounted here (a container sees
/// its own cgroup as the root, while its `/proc/self/cgroup` may still name the host's path).
fn dir_or_root(root: &Path, path: &str) -> PathBuf {
    let dir = root.join(path.trim_start_matches('/'));
    if dir.join("cpu.stat").is_file() {
        dir
    } else {
        root.to_path_buf()
    }
}

fn stat(dir: &Path) -> Option<Vec<(String, u64)>> {
    let text = fs::read_to_string(dir.join("cpu.stat")).ok()?;
    Some(
        text.lines()
            .filter_map(|l| {
                let (k, v) = l.split_once(' ')?;
                Some((k.to_owned(), v.trim().parse().ok()?))
            })
            .collect(),
    )
}

fn field(stat: &[(String, u64)], key: &str) -> Option<u64> {
    stat.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
}

#[allow(clippy::cast_precision_loss)] // quotas and periods are microseconds, far below 2^52
fn v2(dir: &Path) -> Option<CgroupCpu> {
    let stat = stat(dir)?;
    // Without the cpu controller, cpu.stat has only usage: no throttling to report.
    let periods = field(&stat, "nr_periods")?;
    let limit = fs::read_to_string(dir.join("cpu.max")).ok().and_then(|t| {
        let mut it = t.split_whitespace();
        let (quota, period) = (it.next()?, it.next()?);
        let (quota, period): (u64, u64) = (quota.parse().ok()?, period.parse().ok()?);
        (period > 0).then(|| quota as f64 / period as f64)
    });
    Some(CgroupCpu {
        version: 2,
        periods,
        throttled_periods: field(&stat, "nr_throttled")?,
        throttled_s: field(&stat, "throttled_usec")? as f64 / 1e6,
        limit,
    })
}

#[allow(clippy::cast_precision_loss)]
fn v1(dir: &Path) -> Option<CgroupCpu> {
    let stat = stat(dir)?;
    let read = |name: &str| -> Option<i64> {
        fs::read_to_string(dir.join(name)).ok()?.trim().parse().ok()
    };
    let limit = match (read("cpu.cfs_quota_us"), read("cpu.cfs_period_us")) {
        (Some(q), Some(p)) if q > 0 && p > 0 => Some(q as f64 / p as f64),
        _ => None,
    };
    Some(CgroupCpu {
        version: 1,
        periods: field(&stat, "nr_periods")?,
        throttled_periods: field(&stat, "nr_throttled")?,
        throttled_s: field(&stat, "throttled_time")? as f64 / 1e9,
        limit,
    })
}

/// The instruments; their callbacks stay registered while this lives.
#[derive(Debug)]
pub(crate) struct ProcessMetrics {
    _cpu: ObservableCounter<f64>,
    _periods: [ObservableCounter<u64>; 2],
    _throttled: ObservableCounter<f64>,
    _limit: ObservableGauge<f64>,
}

/// Registers the process metrics on `meter`, reading `/proc` and `/sys/fs/cgroup`.
pub(crate) fn register(meter: &Meter) -> ProcessMetrics {
    register_at(meter, Path::new("/proc"), Path::new("/sys/fs/cgroup"))
}

fn register_at(meter: &Meter, proc_root: &Path, cgroup_root: &Path) -> ProcessMetrics {
    let roots = || (proc_root.to_path_buf(), cgroup_root.to_path_buf());
    let version = |c: &CgroupCpu| [KeyValue::new("cgroup.version", i64::from(c.version))];
    let cpu = {
        let (p, _) = roots();
        meter
            .f64_observable_counter("process.cpu.time")
            .with_unit("s")
            .with_description("This process's CPU time, all its threads, by mode")
            .with_callback(move |o| {
                if let Some((user, system)) = cpu_seconds(&p) {
                    o.observe(user, &[KeyValue::new("cpu.mode", "user")]);
                    o.observe(system, &[KeyValue::new("cpu.mode", "system")]);
                }
            })
            .build()
    };
    let periods = {
        let (p, c) = roots();
        meter
            .u64_observable_counter("voidforge.process.cpu.periods")
            .with_unit("{period}")
            .with_description("The process's cgroup's CPU quota periods (the whole cgroup)")
            .with_callback(move |o| {
                if let Some(cpu) = cgroup_cpu(&p, &c) {
                    o.observe(cpu.periods, &version(&cpu));
                }
            })
            .build()
    };
    let throttled_periods = {
        let (p, c) = roots();
        meter
            .u64_observable_counter("voidforge.process.cpu.throttled.periods")
            .with_unit("{period}")
            .with_description("Quota periods in which the process's cgroup was throttled")
            .with_callback(move |o| {
                if let Some(cpu) = cgroup_cpu(&p, &c) {
                    o.observe(cpu.throttled_periods, &version(&cpu));
                }
            })
            .build()
    };
    let throttled = {
        let (p, c) = roots();
        meter
            .f64_observable_counter("voidforge.process.cpu.throttled.time")
            .with_unit("s")
            .with_description("Time the process's cgroup was held off the CPU by its quota")
            .with_callback(move |o| {
                if let Some(cpu) = cgroup_cpu(&p, &c) {
                    o.observe(cpu.throttled_s, &version(&cpu));
                }
            })
            .build()
    };
    let limit = {
        let (p, c) = roots();
        meter
            .f64_observable_gauge("voidforge.process.cpu.limit")
            .with_unit("{cpu}")
            .with_description("The process's cgroup's CPU quota, in CPUs")
            .with_callback(move |o| {
                if let Some(cpu) = cgroup_cpu(&p, &c)
                    && let Some(limit) = cpu.limit
                {
                    o.observe(limit, &version(&cpu));
                }
            })
            .build()
    };
    ProcessMetrics {
        _cpu: cpu,
        _periods: [periods, throttled_periods],
        _throttled: throttled,
        _limit: limit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake `/proc` and `/sys/fs/cgroup` under a directory of its own, removed when dropped.
    struct Tree(PathBuf);

    impl Tree {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "vf-process-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn put(&self, path: &str, text: &str) -> &Self {
            let p = self.0.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
            self
        }
        fn proc(&self) -> PathBuf {
            self.0.join("proc")
        }
        fn cgroup(&self) -> PathBuf {
            self.0.join("cgroup")
        }
        fn read(&self) -> Option<CgroupCpu> {
            cgroup_cpu(&self.proc(), &self.cgroup())
        }
    }

    const V2_STAT: &str = "usage_usec 23853\nuser_usec 18128\nsystem_usec 5724\nnr_periods 40\n\
                           nr_throttled 7\nthrottled_usec 2500000\nnr_bursts 0\nburst_usec 0\n";

    /// An auxiliary vector: (key, value) word pairs, ending with `AT_NULL`.
    fn auxv(pairs: &[(u64, u64)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (k, v) in pairs.iter().chain(&[(0, 0)]) {
            for w in [*k, *v] {
                let w = usize::try_from(w).unwrap();
                out.extend_from_slice(&w.to_ne_bytes());
            }
        }
        out
    }

    const STAT: &str = "4242 (voidforge (serve)) S 1 4242 4242 0 -1 4194560 100 0 0 0 \
                        250 50 0 0 20 0 9 0 123 0 0\n";

    #[test]
    fn process_cpu_is_stat_s_ticks_over_auxv_s_clock() {
        let t = Tree::new();
        assert_eq!(cpu_seconds(&t.proc()), None, "missing: not observed");
        let p = t.0.join("proc/self");
        fs::create_dir_all(&p).unwrap();
        fs::write(
            p.join("auxv"),
            auxv(&[(6, 4096), (AT_CLKTCK, 100), (25, 1)]),
        )
        .unwrap();
        assert_eq!(clock_ticks(&t.proc()), Some(100));
        t.put("proc/self/stat", STAT);
        assert_eq!(
            cpu_seconds(&t.proc()),
            Some((2.5, 0.5)),
            "a name with spaces and ')'"
        );
        t.put("proc/self/stat", "4242 (serve) S 1\n");
        assert_eq!(cpu_seconds(&t.proc()), None, "truncated: not observed");
        fs::write(p.join("auxv"), auxv(&[(6, 4096)])).unwrap();
        t.put("proc/self/stat", STAT);
        assert_eq!(cpu_seconds(&t.proc()), None, "no clock tick: not observed");
    }

    #[test]
    fn this_process_s_own_files_read() {
        // The real /proc on Linux: a clock tick, and the CPU this test spends, a tick or more.
        if cfg!(target_os = "linux") {
            assert!(clock_ticks(Path::new("/proc")).is_some_and(|t| t > 0));
            let (u0, s0) = cpu_seconds(Path::new("/proc")).unwrap();
            let spin = std::time::Instant::now();
            let mut x = 0u64;
            while spin.elapsed() < std::time::Duration::from_millis(100) {
                x = std::hint::black_box(x.wrapping_add(1));
            }
            let (u1, s1) = cpu_seconds(Path::new("/proc")).unwrap();
            assert!(u1 + s1 > u0 + s0, "{u0}+{s0} then {u1}+{s1}");
        }
    }

    #[test]
    fn v2_reads_the_process_s_own_cgroup() {
        let t = Tree::new();
        t.put("proc/self/cgroup", "0::/user.slice/serve.scope\n")
            .put("cgroup/user.slice/serve.scope/cpu.stat", V2_STAT)
            .put("cgroup/user.slice/serve.scope/cpu.max", "50000 100000\n");
        assert_eq!(
            t.read(),
            Some(CgroupCpu {
                version: 2,
                periods: 40,
                throttled_periods: 7,
                throttled_s: 2.5,
                limit: Some(0.5),
            })
        );
        t.put("cgroup/user.slice/serve.scope/cpu.max", "max 100000\n");
        assert_eq!(t.read().unwrap().limit, None, "no quota");
    }

    #[test]
    fn v2_in_a_container_reads_the_root() {
        let t = Tree::new();
        t.put("proc/self/cgroup", "0::/\n")
            .put("cgroup/cpu.stat", V2_STAT)
            .put("cgroup/cpu.max", "200000 100000\n");
        assert_eq!(t.read().unwrap().limit, Some(2.0));
        // A host path not mounted here: the hierarchy's root is the container's own cgroup.
        t.put("proc/self/cgroup", "0::/system.slice/docker-abc.scope\n");
        assert_eq!(t.read().unwrap().periods, 40);
    }

    #[test]
    fn without_the_cpu_controller_there_is_nothing_to_report() {
        let t = Tree::new();
        t.put("proc/self/cgroup", "0::/app.slice/tmux.scope\n").put(
            "cgroup/app.slice/tmux.scope/cpu.stat",
            "usage_usec 28747666439\nuser_usec 25447527643\nsystem_usec 3300138796\n",
        );
        assert_eq!(t.read(), None, "usage only: absent, never a 0");
    }

    #[test]
    fn v1_reads_the_cpu_controller_s_hierarchy() {
        let t = Tree::new();
        t.put(
            "proc/self/cgroup",
            "12:memory:/docker/abc\n4:cpu,cpuacct:/docker/abc\n0::/\n",
        )
        .put(
            "cgroup/cpu,cpuacct/docker/abc/cpu.stat",
            "nr_periods 10\nnr_throttled 3\nthrottled_time 1500000000\n",
        )
        .put("cgroup/cpu,cpuacct/docker/abc/cpu.cfs_quota_us", "25000\n")
        .put(
            "cgroup/cpu,cpuacct/docker/abc/cpu.cfs_period_us",
            "100000\n",
        );
        assert_eq!(
            t.read(),
            Some(CgroupCpu {
                version: 1,
                periods: 10,
                throttled_periods: 3,
                throttled_s: 1.5,
                limit: Some(0.25),
            })
        );
        t.put("cgroup/cpu,cpuacct/docker/abc/cpu.cfs_quota_us", "-1\n");
        assert_eq!(t.read().unwrap().limit, None, "v1's -1: no quota");
    }

    #[test]
    fn missing_or_malformed_files_are_absent() {
        let t = Tree::new();
        assert_eq!(t.read(), None, "no /proc at all (a Mac)");
        t.put("proc/self/cgroup", "0::/a\n");
        assert_eq!(t.read(), None, "no cgroup mount");
        t.put("cgroup/a/cpu.stat", "nr_periods x\nnr_throttled 1\n");
        assert_eq!(t.read(), None, "a malformed field");
    }

    #[test]
    fn a_counter_that_goes_back_is_reported_as_it_is() {
        // A cgroup recreated under a running reader: Prometheus's rate() treats it as a reset.
        let t = Tree::new();
        t.put("proc/self/cgroup", "0::/\n")
            .put("cgroup/cpu.stat", V2_STAT);
        assert_eq!(t.read().unwrap().periods, 40);
        t.put(
            "cgroup/cpu.stat",
            "nr_periods 2\nnr_throttled 0\nthrottled_usec 0\n",
        );
        assert_eq!(t.read().unwrap().periods, 2);
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(feature = "testing")]
    #[test]
    fn the_metrics_carry_only_the_cgroup_version() {
        let local = crate::testing::Local::default();
        let t = Tree::new();
        let p = t.0.join("proc/self");
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("auxv"), auxv(&[(AT_CLKTCK, 100)])).unwrap();
        t.put("proc/self/stat", STAT)
            .put("proc/self/cgroup", "0::/\n")
            .put("cgroup/cpu.stat", V2_STAT)
            .put("cgroup/cpu.max", "50000 100000\n");
        let _m = register_at(&local.meter("test"), &t.proc(), &t.cgroup());
        let get = |name: &str| local.points(name).into_iter().next();
        let mut cpu = local.points("process.cpu.time");
        cpu.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(
            cpu,
            vec![
                (0.5, vec!["cpu.mode=system".to_owned()]),
                (2.5, vec!["cpu.mode=user".to_owned()])
            ]
        );
        let v2 = vec!["cgroup.version=2".to_owned()];
        assert_eq!(
            get("voidforge.process.cpu.periods"),
            Some((40.0, v2.clone()))
        );
        assert_eq!(
            get("voidforge.process.cpu.throttled.periods"),
            Some((7.0, v2.clone()))
        );
        assert_eq!(
            get("voidforge.process.cpu.throttled.time"),
            Some((2.5, v2.clone()))
        );
        assert_eq!(get("voidforge.process.cpu.limit"), Some((0.5, v2)));
    }
}
