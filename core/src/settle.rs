//! Waiting for the lab to settle after a step of `routing apply`.
//!
//! Only signals that don't depend on the routing protocol, so every
//! routing set is judged the same way:
//!
//! - lab CPU: the routers' cgroup cpu.stat files, read from the host every
//!   second (no `docker exec`; all of them in well under a millisecond);
//! - route counts: `show ipv6 route summary json` (routes per type, in the
//!   RIB and the FIB) from a few sampled routers every SAMPLE_EVERY;
//! - host memory: /proc/meminfo; the apply stops if it runs low.
//!
//! The lab has settled when lab CPU has stayed under the threshold and the
//! sampled counts haven't changed for `quiet`. Protocol timers can leave
//! quiet gaps in the middle of converging (IS-IS waits for its LSP
//! generation timer), so `quiet` must be longer than the longest one.

use std::fs;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};

use crate::docker;

/// How often lab CPU and memory are read.
pub const CPU_EVERY: Duration = Duration::from_secs(1);
/// How often the sampled routers are asked for route counts.
pub const SAMPLE_EVERY: Duration = Duration::from_secs(5);
/// Longest wait for one router's route counts: a sample that doesn't
/// answer counts as a change (the router is busy), and the loop goes on.
pub const SAMPLE_TIMEOUT: Duration = Duration::from_secs(10);
/// Most routers asked for route counts.
pub const MAX_SAMPLE: usize = 16;
/// Stop when less than this share of host memory is available.
pub const MIN_MEMORY_FREE: f64 = 0.15;
/// Host CPU time of one `docker exec` running a small vtysh command
/// (measured: 43-48 ms), for estimating what sampling costs.
pub const EXEC_COST: Duration = Duration::from_millis(45);
/// How long the idle lab is measured before the first step.
pub const BASELINE: Duration = Duration::from_secs(3);

/// Seconds of nothing changing that count as settled, unless the routing
/// sets (set.yaml `quiet`) or `--quiet` say otherwise.
pub const DEFAULT_QUIET: u64 = 15;

/// Lab CPU under which it counts as quiet: half again the idle lab, plus
/// half a CPU for noise. The idle level grows as routing comes up (every
/// session and adjacency has keepalives or hellos), so after each step it
/// is taken again from the step's quiet window.
pub fn threshold(idle_cpus: f64) -> f64 {
    idle_cpus * 1.5 + 0.5
}

/// The routers' cgroup cpu.stat files.
pub struct LabCpu {
    files: Vec<PathBuf>,
}

impl LabCpu {
    /// Find the cpu.stat file of every running container in the lab.
    /// None if there are none (cgroup v1, or a layout not known here).
    pub fn open(lab_name: &str) -> Result<Option<LabCpu>> {
        let files: Vec<PathBuf> = docker::running_container_ids(lab_name)?
            .iter()
            .filter_map(|(id, _)| cpu_stat_file(id))
            .collect();
        Ok((!files.is_empty()).then_some(LabCpu { files }))
    }

    pub fn routers(&self) -> usize {
        self.files.len()
    }

    /// CPU time used by the lab's routers so far, in microseconds.
    pub fn usage_usec(&self) -> u64 {
        self.files
            .iter()
            .filter_map(|f| fs::read_to_string(f).ok())
            .filter_map(|t| parse_usage(&t))
            .sum()
    }

    /// Average CPUs the lab uses over `over`.
    pub fn measure(&self, over: Duration) -> f64 {
        let (u0, t0) = (self.usage_usec(), Instant::now());
        sleep(over);
        cpus(u0, self.usage_usec(), t0.elapsed())
    }
}

/// cgroup v2 with the systemd driver, then with the cgroupfs driver.
fn cpu_stat_file(id: &str) -> Option<PathBuf> {
    [
        format!("/sys/fs/cgroup/system.slice/docker-{id}.scope/cpu.stat"),
        format!("/sys/fs/cgroup/docker/{id}/cpu.stat"),
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

fn parse_usage(cpu_stat: &str) -> Option<u64> {
    cpu_stat
        .lines()
        .find_map(|l| l.strip_prefix("usage_usec "))
        .and_then(|v| v.trim().parse().ok())
}

fn cpus(before_usec: u64, after_usec: u64, took: Duration) -> f64 {
    after_usec.saturating_sub(before_usec) as f64 / 1e6 / took.as_secs_f64().max(1e-3)
}

/// Share of host memory available (MemAvailable / MemTotal).
pub fn memory_free() -> Option<f64> {
    parse_meminfo(&fs::read_to_string("/proc/meminfo").ok()?)
}

fn parse_meminfo(text: &str) -> Option<f64> {
    let field = |name: &str| -> Option<f64> {
        text.lines()
            .find_map(|l| l.strip_prefix(name))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let total = field("MemTotal:")?;
    (total > 0.0).then(|| field("MemAvailable:").map(|avail| avail / total))?
}

/// Routes per type: (type, in the RIB, in the FIB).
pub type Counts = Vec<(String, u64, u64)>;

/// Read `show ipv6 route summary json`.
pub fn parse_route_summary(json: &str) -> Option<Counts> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let mut counts: Counts = v["routes"]
        .as_array()?
        .iter()
        .map(|r| {
            (
                r["type"].as_str().unwrap_or_default().to_string(),
                r["rib"].as_u64().unwrap_or_default(),
                r["fib"].as_u64().unwrap_or_default(),
            )
        })
        .collect();
    counts.sort();
    Some(counts)
}

/// Route counts of each container (None where asking failed).
pub fn route_counts(containers: &[String]) -> Vec<Option<Counts>> {
    docker::parallel(containers, MAX_SAMPLE, |c| {
        docker::exec(c, "vtysh -c 'show ipv6 route summary json'", SAMPLE_TIMEOUT)
            .ok()
            .and_then(|out| parse_route_summary(&out))
    })
}

/// Decides when the lab has settled, from samples fed to it. Times are
/// seconds since the step's apply finished.
pub struct Tracker {
    quiet: f64,
    threshold: f64,
    /// Last time CPU was over the threshold or the counts changed, and
    /// which it was.
    last_change: f64,
    pub last_cause: Option<&'static str>,
    /// Last time the counts changed (or a router didn't answer).
    last_routes_change: f64,
    routes: Option<Vec<Option<Counts>>>,
    /// (time, CPUs) of every CPU reading.
    cpu: Vec<(f64, f64)>,
    pub peak_cpus: f64,
}

/// How a step settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// CPU stayed under the threshold and route counts stayed unchanged for `quiet`.
    Quiet,
    /// CPU stayed flat above the threshold with route counts unchanged for `2 * quiet`.
    Plateau,
}

impl Tracker {
    pub fn new(threshold: f64, quiet: Duration) -> Tracker {
        Tracker {
            quiet: quiet.as_secs_f64(),
            threshold,
            last_change: 0.0,
            last_cause: None,
            last_routes_change: 0.0,
            routes: None,
            cpu: Vec::new(),
            peak_cpus: 0.0,
        }
    }

    /// The lab used `cpus` on average over the second up to `t`.
    pub fn cpu(&mut self, t: f64, cpus: f64) {
        self.peak_cpus = self.peak_cpus.max(cpus);
        self.cpu.push((t, cpus));
        if cpus > self.threshold {
            self.last_change = t;
            self.last_cause = Some("cpu");
        }
    }

    /// The sampled routers' counts at `t`.
    /// A router that didn't answer is busy: that counts as a change.
    pub fn routes(&mut self, t: f64, counts: Vec<Option<Counts>>) {
        if counts.iter().any(Option::is_none) {
            self.last_change = t;
            self.last_routes_change = t;
            self.last_cause = Some("no answer");
        } else if self.routes.as_ref().is_some_and(|r| *r != counts) {
            self.last_change = t;
            self.last_routes_change = t;
            self.last_cause = Some("routes");
        }
        self.routes = Some(counts);
    }

    /// CPU readings in (from, to].
    fn window(&self, from: f64, to: f64) -> Vec<f64> {
        self.cpu
            .iter()
            .filter(|(at, _)| *at > from && *at <= to)
            .map(|(_, c)| *c)
            .collect()
    }

    /// Average lab CPU over the last `quiet` seconds up to `t`: once
    /// settled, the lab's idle level with the routing it has now.
    pub fn quiet_cpus(&self, t: f64) -> Option<f64> {
        let w = self.window(t - self.quiet, t);
        (!w.is_empty()).then(|| mean(&w))
    }

    /// Settled: CPU under the threshold and counts unchanged for `quiet`;
    /// or a plateau (see `plateau`).
    pub fn settled(&self, t: f64) -> bool {
        self.settled_how(t).is_some()
    }

    /// Whether and how the lab has settled at `t`.
    pub fn settled_how(&self, t: f64) -> Option<Settled> {
        if self.quiet <= 0.0 || t - self.last_change >= self.quiet {
            Some(Settled::Quiet)
        } else if self.plateau(t) {
            Some(Settled::Plateau)
        } else {
            None
        }
    }

    /// The lab has settled at a higher CPU level than the threshold allows:
    /// counts unchanged for twice `quiet`, and lab CPU over the last
    /// `quiet` flat against the `quiet` before it (within a fifth, plus a
    /// quarter CPU), with no reading over twice its average plus half a
    /// CPU. A step can raise the lab's background work for good (IS-IS
    /// refreshing more LSPs, and every router running SPF for each); a
    /// storm doesn't look like this: counts change, or CPU swings.
    pub fn plateau(&self, t: f64) -> bool {
        let q = self.quiet;
        if q <= 0.0 || t < 2.0 * q || t - self.last_routes_change < 2.0 * q {
            return false;
        }
        let (now, before) = (self.window(t - q, t), self.window(t - 2.0 * q, t - q));
        // Require readings across both windows, tolerating slow route-count
        // samples stretching loop iterations past 1 s.
        let min_samples = ((q / 5.0).ceil() as usize).max(2);
        if now.len() < min_samples || before.len() < min_samples {
            return false;
        }
        let (m_now, m_before) = (mean(&now), mean(&before));
        (m_now - m_before).abs() <= 0.2 * m_before + 0.25
            && now.iter().all(|c| *c <= 2.0 * m_now + 0.5)
    }

    /// The sampled routers' latest counts, added up: (RIB, FIB).
    pub fn totals(&self) -> (u64, u64) {
        self.routes
            .iter()
            .flatten()
            .flatten()
            .flatten()
            .fold((0, 0), |(r, f), (_, rib, fib)| (r + rib, f + fib))
    }
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

pub struct Options {
    pub quiet: Duration,
    pub timeout: Duration,
}

/// How a step settled.
pub struct Outcome {
    pub took: Duration,
    pub peak_cpus: f64,
    /// Average lab CPU over the quiet window, when settled: the idle level
    /// the next step's threshold is worked out from.
    pub idle_cpus: Option<f64>,
    /// Settled on a plateau: above the threshold, but flat.
    pub plateau: bool,
    /// `docker exec`s run to sample route counts.
    pub execs: usize,
}

/// Wait until the lab settles: lab CPU under `threshold` (when `cpu` is
/// known) and `sample`'s route counts unchanged, for `options.quiet`.
/// Gives up (the error) on Ctrl-C, low memory, or after `options.timeout`;
/// the outcome says what was seen either way.
pub fn wait(
    cpu: Option<&LabCpu>,
    sample: &[String],
    threshold: f64,
    options: &Options,
) -> (Outcome, Option<anyhow::Error>) {
    let start = Instant::now();
    let mut tracker = Tracker::new(threshold, options.quiet);
    let mut execs = 0;
    let mut next_sample = 0.0;
    let mut usage = cpu.map(LabCpu::usage_usec).unwrap_or_default();
    let mut last = start;
    let result: Result<Settled, anyhow::Error> = loop {
        let t = start.elapsed().as_secs_f64();
        if t >= next_sample {
            let counts = route_counts(sample);
            let sampled_at = start.elapsed().as_secs_f64();
            tracker.routes(sampled_at, counts);
            execs += sample.len();
            // Space samples from when the previous sample finished so a slow
            // sample never causes a back-to-back catch-up storm.
            next_sample = sampled_at + SAMPLE_EVERY.as_secs_f64();
        }
        let t = start.elapsed().as_secs_f64();
        if t > 0.0
            && let Some(how) = tracker.settled_how(t)
        {
            break Ok(how);
        }
        if crate::interrupt::requested() {
            break Err(anyhow!(
                "stopped (Ctrl-C) while waiting to settle; the routing applied so far stays \
                 on the routers, and running the command again continues from there"
            ));
        }
        if start.elapsed() > options.timeout {
            let (rib, fib) = tracker.totals();
            let why = match tracker.last_cause {
                Some("cpu") => format!("lab CPU still going over {threshold:.2} CPUs"),
                Some("no answer") => "sampled routers not answering (busy, or stopped)".to_string(),
                _ => format!(
                    "route counts still changing ({rib} in the RIB, {fib} in the FIB on {} \
                     sampled routers)",
                    sample.len()
                ),
            };
            break Err(anyhow!(
                "not settled after {} s: {why}; the routing applied so far stays on the \
                 routers, and running the command again continues from there",
                options.timeout.as_secs(),
            ));
        }
        if let Some(free) = memory_free()
            && free < MIN_MEMORY_FREE
        {
            break Err(anyhow!(
                "host memory is low ({:.0}% available, stopping under {:.0}%); the routing \
                 applied so far stays on the routers",
                free * 100.0,
                MIN_MEMORY_FREE * 100.0
            ));
        }
        sleep(CPU_EVERY);
        let now = Instant::now();
        if let Some(cpu) = cpu {
            let u = cpu.usage_usec();
            tracker.cpu(start.elapsed().as_secs_f64(), cpus(usage, u, now - last));
            usage = u;
        }
        last = now;
    };
    let (settled_how, error) = match result {
        Ok(how) => (Some(how), None),
        Err(e) => (None, Some(e)),
    };
    let took = start.elapsed();
    let outcome = Outcome {
        took,
        peak_cpus: tracker.peak_cpus,
        idle_cpus: settled_how
            .is_some()
            .then(|| tracker.quiet_cpus(took.as_secs_f64()))
            .flatten(),
        plateau: settled_how == Some(Settled::Plateau),
        execs,
    };
    (outcome, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_host_files() {
        let stat = "usage_usec 11804464\nuser_usec 8492246\nsystem_usec 3312218\n";
        assert_eq!(parse_usage(stat), Some(11804464));
        assert_eq!(parse_usage("nothing"), None);
        let mem = "MemTotal:       1000 kB\nMemFree: 10 kB\nMemAvailable:    250 kB\n";
        assert_eq!(parse_meminfo(mem), Some(0.25));
        assert_eq!(parse_meminfo("MemTotal: 0 kB\nMemAvailable: 0 kB\n"), None);
        assert!((cpus(0, 2_000_000, Duration::from_secs(1)) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn parses_route_summary() {
        let json = r#"{"routes":[
            {"fib":79,"rib":79,"type":"isis"},
            {"fib":35,"rib":35,"type":"connected"}],
            "routesTotal":114,"routesTotalFib":114}"#;
        assert_eq!(
            parse_route_summary(json).unwrap(),
            [
                ("connected".to_string(), 35, 35),
                ("isis".to_string(), 79, 79)
            ]
        );
        assert_eq!(parse_route_summary("% Unknown command"), None);
    }

    fn counts(isis: u64) -> Vec<Option<Counts>> {
        vec![
            Some(vec![("isis".to_string(), isis, isis)]),
            Some(vec![("connected".to_string(), 3, 3)]),
        ]
    }

    #[test]
    fn plateau_above_the_threshold() {
        // Threshold 1 CPU; the lab settles at a steady 3.4 (with a little
        // noise), counts unchanged: settled once two quiet windows (20 s)
        // are flat.
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        for s in 1..=19 {
            t.cpu(s as f64, 3.4 + if s % 2 == 0 { 0.2 } else { -0.2 });
            assert!(!t.settled(s as f64), "{s}");
        }
        t.cpu(20.0, 3.4);
        assert!(t.plateau(20.0));
        assert!(t.settled(20.0));
        assert!((t.quiet_cpus(20.0).unwrap() - 3.4).abs() < 0.05);

        // Still coming down (6 -> 3): not flat.
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        for s in 1..=20 {
            t.cpu(s as f64, 6.0 - 0.15 * s as f64);
        }
        assert!(!t.plateau(20.0));

        // Flat on average but bursty: not settled.
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        for s in 1..=20 {
            t.cpu(s as f64, if s % 5 == 0 { 12.0 } else { 1.0 });
        }
        assert!(!t.plateau(20.0));

        // Flat, but the counts changed within twice quiet: not yet.
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        t.routes(5.0, counts(11));
        for s in 1..=24 {
            t.cpu(s as f64, 3.0);
        }
        assert!(!t.plateau(24.0));
        t.cpu(25.0, 3.0);
        assert!(t.plateau(25.0));

        // Slower sampling (every 2 s instead of 1 s) still detects a plateau.
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        for s in (2..=20).step_by(2) {
            t.cpu(s as f64, 3.0);
        }
        assert_eq!(t.settled_how(20.0), Some(Settled::Plateau));

        // Zero quiet settles immediately as Quiet, not Plateau.
        let t = Tracker::new(1.0, Duration::ZERO);
        assert_eq!(t.settled_how(0.1), Some(Settled::Quiet));
    }

    #[test]
    fn no_answer_is_not_settled() {
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        t.routes(5.0, vec![None, None]);
        t.routes(10.0, vec![None, None]);
        assert!(!t.settled(15.0));
        assert_eq!(t.last_cause, Some("no answer"));
        // Answering again is itself a change (it may have changed meanwhile).
        t.routes(15.0, counts(10));
        assert!(!t.settled(24.0));
        assert!(t.settled(25.0));
    }

    #[test]
    fn settles_after_quiet() {
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        // Busy until 4 s, then quiet: settled 10 s later.
        for s in 1..=4 {
            t.cpu(s as f64, 20.0);
        }
        for s in 5..=13 {
            t.cpu(s as f64, 0.5);
            assert!(!t.settled(s as f64), "{s}");
        }
        t.cpu(14.0, 0.5);
        assert!(t.settled(14.0));
        assert_eq!(t.peak_cpus, 20.0);
        assert_eq!(t.last_cause, Some("cpu"));
        // The quiet window (after 4 s) averages 0.5: the new idle level.
        assert_eq!(t.quiet_cpus(14.0), Some(0.5));
    }

    #[test]
    fn route_changes_restart_the_wait() {
        // CPU quiet all along (a protocol timer running), routes change at
        // 25 s: not settled until 35 s.
        let mut t = Tracker::new(1.0, Duration::from_secs(10));
        t.routes(0.0, counts(10));
        t.routes(5.0, counts(10));
        assert!(!t.settled(9.0));
        assert!(t.settled(10.0));
        t.routes(25.0, counts(79));
        assert_eq!(t.last_cause, Some("routes"));
        assert!(!t.settled(34.0));
        assert!(t.settled(35.0));
        assert_eq!(t.totals(), (82, 82));
    }
}
