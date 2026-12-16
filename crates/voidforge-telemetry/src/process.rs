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
//! The cgroup's directory is found through `/proc/self/mountinfo`: the cgroup mount whose root
//! holds the process's cgroup path, at that mount's point plus the path below its root. That is
//! the host's own path under a mount of the whole hierarchy, and the mount point itself in a
//! container whose mount is rebased onto its own cgroup. A cgroup no mount here holds is not
//! read: no fallback to some other group's numbers (R2 on f1399d7, RULING-3).
//!
//! Anything unreadable (not Linux, no `/proc`, no `cpu` controller, our cgroup not mounted here,
//! a malformed file) is not observed: the series is absent, never a healthy 0. Nothing here is needed to serve. `unsafe`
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

/// Reads the process's cgroup's CPU figures: `proc_root` is `/proc`, and the mount points in
/// its `mountinfo` are under `fs_root` (`/`). None if there's no cgroup with a `cpu` controller
/// to read, or ours isn't mounted here.
pub(crate) fn cgroup_cpu(proc_root: &Path, fs_root: &Path) -> Option<CgroupCpu> {
    let own = fs::read_to_string(proc_root.join("self/cgroup")).ok()?;
    let mounts = mounts(proc_root)?;
    // v2: one line, "0::<path>". A container with its own cgroup namespace sees "0::/".
    if let Some(path) = own.lines().find_map(|l| l.strip_prefix("0::"))
        && let Some(cpu) = mounts
            .iter()
            .filter(|m| m.fs_type == "cgroup2")
            .find_map(|m| v2(&m.dir_of(fs_root, path)?))
    {
        return Some(cpu);
    }
    // v1: "<id>:<controllers>:<path>", the line whose controllers include cpu; its mount is the
    // cgroup (v1) one whose options name cpu.
    let path = own.lines().find_map(|l| {
        let mut parts = l.splitn(3, ':');
        let (_, controllers, path) = (parts.next()?, parts.next()?, parts.next()?);
        controllers.split(',').any(|c| c == "cpu").then_some(path)
    })?;
    mounts
        .iter()
        .filter(|m| m.fs_type == "cgroup" && m.options.split(',').any(|o| o == "cpu"))
        .find_map(|m| v1(&m.dir_of(fs_root, path)?))
}

/// A cgroup mount, from `/proc/self/mountinfo`.
#[derive(Debug, PartialEq)]
struct Mount {
    /// The cgroup path the mount shows at its point: `/` for the whole hierarchy, the
    /// container's own cgroup for a rebased mount.
    root: String,
    point: String,
    fs_type: String,
    /// The superblock's options: v1's name its controllers.
    options: String,
}

impl Mount {
    /// The directory of cgroup `path` under this mount, if the mount holds it: the mount's root
    /// is `path` or one of its ancestors. Otherwise None, never another group's directory.
    fn dir_of(&self, fs_root: &Path, path: &str) -> Option<PathBuf> {
        let below = if self.root == "/" {
            path.strip_prefix('/')?
        } else {
            let rest = path.strip_prefix(self.root.as_str())?;
            if rest.is_empty() {
                rest
            } else {
                rest.strip_prefix('/')?
            }
        };
        if below.split('/').any(|c| c == "..") {
            return None;
        }
        Some(fs_root.join(self.point.trim_start_matches('/')).join(below))
    }
}

/// The cgroup mounts in `/proc/self/mountinfo`: "id parent dev root point options [optional...]
/// - type source superoptions", with spaces and the like escaped as octal (`\040`).
fn mounts(proc_root: &Path) -> Option<Vec<Mount>> {
    let text = fs::read_to_string(proc_root.join("self/mountinfo")).ok()?;
    Some(
        text.lines()
            .filter_map(|l| {
                let (front, back) = l.split_once(" - ")?;
                let front: Vec<&str> = front.split(' ').collect();
                let mut back = back.split(' ');
                let (fs_type, _source, options) = (back.next()?, back.next()?, back.next()?);
                if !fs_type.starts_with("cgroup") {
                    return None;
                }
                Some(Mount {
                    root: unescape(front.get(3)?),
                    point: unescape(front.get(4)?),
                    fs_type: fs_type.to_owned(),
                    options: options.to_owned(),
                })
            })
            .collect(),
    )
}

/// mountinfo's octal escapes (`\040` a space, `\011` a tab, `\012` a newline, `\134` a
/// backslash).
fn unescape(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut rest = field;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let code = rest
            .get(i + 1..i + 4)
            .and_then(|o| u8::from_str_radix(o, 8).ok());
        if let Some(c) = code {
            out.push(char::from(c));
            rest = &rest[i + 4..];
        } else {
            out.push('\\');
            rest = &rest[i + 1..];
        }
    }
    out.push_str(rest);
    out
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

/// Registers the process metrics on `meter`, reading `/proc` and the cgroup mounts it names.
pub(crate) fn register(meter: &Meter) -> ProcessMetrics {
    register_at(meter, Path::new("/proc"), Path::new("/"))
}

fn register_at(meter: &Meter, proc_root: &Path, fs_root: &Path) -> ProcessMetrics {
    let roots = || (proc_root.to_path_buf(), fs_root.to_path_buf());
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

    /// A fake `/proc` and file system root under a directory of its own, removed when dropped.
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
        fn read(&self) -> Option<CgroupCpu> {
            cgroup_cpu(&self.proc(), &self.0)
        }
    }

    const V2_STAT: &str = "usage_usec 23853\nuser_usec 18128\nsystem_usec 5724\nnr_periods 40\n\
                           nr_throttled 7\nthrottled_usec 2500000\nnr_bursts 0\nburst_usec 0\n";
    /// R2's probe: an unrelated group's figures, which must never be reported as ours.
    const OTHER_STAT: &str = "nr_periods 100\nnr_throttled 50\nthrottled_usec 5000000\n";
    /// The whole v2 hierarchy at /sys/fs/cgroup (a host; a container with its own namespace).
    const V2_HOST: &str = "46 43 0:29 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime shared:7 - \
                           cgroup2 cgroup2 rw,nsdelegate,memory_recursiveprot\n";
    /// v1: the cpu controller's hierarchy, and another controller's.
    const V1_HOST: &str = "30 25 0:26 / /sys/fs/cgroup/cpu,cpuacct rw,nosuid shared:11 - cgroup \
                           cgroup rw,cpu,cpuacct\n\
                           31 25 0:27 / /sys/fs/cgroup/memory rw,nosuid shared:12 - cgroup cgroup \
                           rw,memory\n";
    const V1_STAT: &str = "nr_periods 10\nnr_throttled 3\nthrottled_time 1500000000\n";
    /// R2's probe in v1's form: another group's figures.
    const OTHER_V1_STAT: &str = "nr_periods 100\nnr_throttled 50\nthrottled_time 5000000000\n";

    /// A mount of `fs_type` with root `root` at `point`, and superblock options `options`.
    fn mount(root: &str, point: &str, fs_type: &str, options: &str) -> String {
        format!("1400 1390 0:29 {root} {point} rw,nosuid master:7 - {fs_type} cgroup {options}\n")
    }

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
        t.put("proc/self/mountinfo", V2_HOST)
            .put("proc/self/cgroup", "0::/user.slice/serve.scope\n")
            .put("sys/fs/cgroup/user.slice/serve.scope/cpu.stat", V2_STAT)
            .put(
                "sys/fs/cgroup/user.slice/serve.scope/cpu.max",
                "50000 100000\n",
            );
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
        t.put(
            "sys/fs/cgroup/user.slice/serve.scope/cpu.max",
            "max 100000\n",
        );
        assert_eq!(t.read().unwrap().limit, None, "no quota");
    }

    #[test]
    fn v2_in_a_container_reads_its_own_cgroup() {
        // Its own cgroup namespace: the path is "/", the whole (namespaced) hierarchy's root.
        let t = Tree::new();
        t.put("proc/self/mountinfo", V2_HOST)
            .put("proc/self/cgroup", "0::/\n")
            .put("sys/fs/cgroup/cpu.stat", V2_STAT)
            .put("sys/fs/cgroup/cpu.max", "200000 100000\n");
        assert_eq!(t.read().unwrap().limit, Some(2.0));
        // No namespace: the host's path, and a mount rebased onto it (root = that path).
        let path = "/system.slice/docker-abc.scope";
        t.put("proc/self/cgroup", &format!("0::{path}\n")).put(
            "proc/self/mountinfo",
            &mount(path, "/sys/fs/cgroup", "cgroup2", "rw"),
        );
        assert_eq!(t.read().unwrap().periods, 40, "the rebased mount is ours");
    }

    /// R2 on f1399d7: our cgroup isn't mounted here, but the hierarchy's root has a cpu.stat.
    /// Those are another group's numbers: absent, never reported as ours.
    #[test]
    fn v2_an_unrelated_root_is_absent() {
        let t = Tree::new();
        t.put("proc/self/mountinfo", V2_HOST)
            .put("proc/self/cgroup", "0::/unmounted-own-group\n")
            .put("sys/fs/cgroup/cpu.stat", OTHER_STAT)
            .put("sys/fs/cgroup/cpu.max", "50000 100000\n");
        assert_eq!(t.read(), None, "the hierarchy's root is not our group");
        let own = "0::/system.slice/docker-abc.scope\n";
        t.put("proc/self/cgroup", own).put(
            "proc/self/mountinfo",
            &mount(
                "/system.slice/docker-other.scope",
                "/sys/fs/cgroup",
                "cgroup2",
                "rw",
            ),
        );
        assert_eq!(t.read(), None, "a mount rebased onto another group");
        t.put("proc/self/cgroup", "0::/\n").put(
            "proc/self/mountinfo",
            &mount("/..", "/sys/fs/cgroup", "cgroup2", "rw"),
        );
        assert_eq!(t.read(), None, "a mount from outside our namespace");
        t.put("proc/self/cgroup", "0::/system.slice/docker-abcd.scope\n")
            .put(
                "proc/self/mountinfo",
                &mount(
                    "/system.slice/docker-abc",
                    "/sys/fs/cgroup",
                    "cgroup2",
                    "rw",
                ),
            );
        assert_eq!(
            t.read(),
            None,
            "a name that only starts like the mount's root"
        );
    }

    #[test]
    fn without_the_cpu_controller_there_is_nothing_to_report() {
        let t = Tree::new();
        t.put("proc/self/mountinfo", V2_HOST)
            .put("proc/self/cgroup", "0::/app.slice/tmux.scope\n")
            .put(
                "sys/fs/cgroup/app.slice/tmux.scope/cpu.stat",
                "usage_usec 28747666439\nuser_usec 25447527643\nsystem_usec 3300138796\n",
            )
            .put("sys/fs/cgroup/cpu.stat", OTHER_STAT);
        assert_eq!(
            t.read(),
            None,
            "usage only: absent, never a 0, never the root's"
        );
    }

    #[test]
    fn v1_reads_the_cpu_controller_s_hierarchy() {
        let t = Tree::new();
        let dir = "sys/fs/cgroup/cpu,cpuacct/docker/abc";
        t.put("proc/self/mountinfo", V1_HOST)
            .put(
                "proc/self/cgroup",
                "12:memory:/docker/abc\n4:cpu,cpuacct:/docker/abc\n0::/\n",
            )
            .put(&format!("{dir}/cpu.stat"), V1_STAT)
            .put(&format!("{dir}/cpu.cfs_quota_us"), "25000\n")
            .put(&format!("{dir}/cpu.cfs_period_us"), "100000\n");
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
        t.put(&format!("{dir}/cpu.cfs_quota_us"), "-1\n");
        assert_eq!(t.read().unwrap().limit, None, "v1's -1: no quota");
    }

    #[test]
    fn v1_in_a_container_reads_its_rebased_mount() {
        let t = Tree::new();
        t.put(
            "proc/self/mountinfo",
            &mount(
                "/docker/abc",
                "/sys/fs/cgroup/cpu,cpuacct",
                "cgroup",
                "rw,cpu,cpuacct",
            ),
        )
        .put("proc/self/cgroup", "4:cpu,cpuacct:/docker/abc\n")
        .put("sys/fs/cgroup/cpu,cpuacct/cpu.stat", V1_STAT);
        assert_eq!(t.read().unwrap().periods, 10);
    }

    #[test]
    fn v1_an_unrelated_root_is_absent() {
        let t = Tree::new();
        t.put("proc/self/mountinfo", V1_HOST)
            .put("proc/self/cgroup", "4:cpu,cpuacct:/docker/abc\n")
            .put("sys/fs/cgroup/cpu,cpuacct/cpu.stat", OTHER_V1_STAT)
            .put("sys/fs/cgroup/cpu,cpuacct/cpu.cfs_quota_us", "50000\n")
            .put("sys/fs/cgroup/cpu,cpuacct/cpu.cfs_period_us", "100000\n");
        assert_eq!(t.read(), None, "the controller's root is not our group");
        t.put(
            "proc/self/mountinfo",
            &mount(
                "/docker/other",
                "/sys/fs/cgroup/cpu,cpuacct",
                "cgroup",
                "rw,cpu,cpuacct",
            ),
        );
        assert_eq!(t.read(), None, "a mount rebased onto another group");
        t.put(
            "proc/self/mountinfo",
            &mount(
                "/docker/abc",
                "/sys/fs/cgroup/memory",
                "cgroup",
                "rw,memory",
            ),
        )
        .put("sys/fs/cgroup/memory/cpu.stat", V1_STAT);
        assert_eq!(t.read(), None, "our group, but another controller's mount");
    }

    #[test]
    fn mountinfo_s_escapes_are_read() {
        assert_eq!(unescape("/sys/fs/my\\040cgroup"), "/sys/fs/my cgroup");
        assert_eq!(unescape("/a\\134b"), "/a\\b");
        assert_eq!(unescape("/trailing\\"), "/trailing\\");
        let t = Tree::new();
        t.put(
            "proc/self/mountinfo",
            &mount("/", "/sys/fs/my\\040cgroup", "cgroup2", "rw"),
        )
        .put("proc/self/cgroup", "0::/a\n")
        .put("sys/fs/my cgroup/a/cpu.stat", V2_STAT);
        assert_eq!(t.read().unwrap().periods, 40);
    }

    #[test]
    fn this_process_s_mounts_parse() {
        if cfg!(target_os = "linux") {
            assert!(mounts(Path::new("/proc")).is_some());
        }
    }

    #[test]
    fn missing_or_malformed_files_are_absent() {
        let t = Tree::new();
        assert_eq!(t.read(), None, "no /proc at all (a Mac)");
        t.put("proc/self/cgroup", "0::/a\n")
            .put("sys/fs/cgroup/a/cpu.stat", V2_STAT);
        assert_eq!(t.read(), None, "no mountinfo");
        t.put("proc/self/mountinfo", "");
        assert_eq!(t.read(), None, "no cgroup mount");
        t.put("proc/self/mountinfo", V2_HOST)
            .put("sys/fs/cgroup/a/cpu.stat", "nr_periods x\nnr_throttled 1\n");
        assert_eq!(t.read(), None, "a malformed field");
    }

    #[test]
    fn a_counter_that_goes_back_is_reported_as_it_is() {
        // A cgroup recreated under a running reader: Prometheus's rate() treats it as a reset.
        let t = Tree::new();
        t.put("proc/self/mountinfo", V2_HOST)
            .put("proc/self/cgroup", "0::/\n")
            .put("sys/fs/cgroup/cpu.stat", V2_STAT);
        assert_eq!(t.read().unwrap().periods, 40);
        t.put(
            "sys/fs/cgroup/cpu.stat",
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
            .put("proc/self/mountinfo", V2_HOST)
            .put("proc/self/cgroup", "0::/\n")
            .put("sys/fs/cgroup/cpu.stat", V2_STAT)
            .put("sys/fs/cgroup/cpu.max", "50000 100000\n");
        let _m = register_at(&local.meter("test"), &t.proc(), &t.0);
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
