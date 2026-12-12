//! The record `routing apply` keeps: a row per step, appended to
//! <lab>/logs/routing-apply.csv as soon as the step ends (so a stopped
//! run's steps are there too). Outside build/, so builds don't clear it:
//! it collects comparison data across runs and routing sets.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::lab::Lab;

pub const LOG_DIR: &str = "logs";
pub const LOG_FILE: &str = "routing-apply.csv";

pub const COLUMNS: [&str; 19] = [
    "run",
    "sets",
    "vars",
    "batches",
    "only",
    "step",
    "name",
    "routers",
    "lines_added",
    "lines_removed",
    "failed",
    "apply_s",
    "settled",
    "settle_s",
    "lab_cpu_s",
    "peak_cpus",
    "sample_execs",
    "quiet_s",
    "quiet_under_cpus",
];

/// What is the same for every step of a run.
#[derive(Debug, Clone)]
pub struct Run {
    /// UTC start time, e.g. 2026-12-05T16:04:05Z.
    pub started: String,
    pub sets: String,
    pub vars: String,
    pub batches: String,
    pub only: String,
    pub quiet_s: Option<u64>,
}

/// One step.
#[derive(Debug, Clone, Default)]
pub struct Step {
    /// 1-based, in this run.
    pub number: usize,
    pub name: String,
    pub routers: usize,
    pub lines_added: usize,
    pub lines_removed: usize,
    pub failed: usize,
    pub apply_s: f64,
    /// yes, no (timed out, stopped, memory low), or - (not waited for).
    pub settled: &'static str,
    /// How it settled: quiet (under the threshold) or plateau (CPU flat
    /// above it); "" if it didn't.
    pub settled_on: &'static str,
    pub settle_s: Option<f64>,
    /// The routers' CPU time from the start of the apply to the end of the
    /// wait (None if it couldn't be read).
    pub lab_cpu_s: Option<f64>,
    pub peak_cpus: Option<f64>,
    pub sample_execs: usize,
    /// Lab CPU the step had to stay under to count as quiet.
    pub quiet_under_cpus: Option<f64>,
}

pub fn path(lab: &Lab) -> PathBuf {
    lab.root.join(LOG_DIR).join(LOG_FILE)
}

/// The CSV line for `step` of `run`.
pub fn line(run: &Run, step: &Step) -> String {
    let opt = |v: Option<f64>, digits: usize| v.map_or(String::new(), |v| format!("{v:.digits$}"));
    [
        run.started.clone(),
        run.sets.clone(),
        run.vars.clone(),
        run.batches.clone(),
        run.only.clone(),
        step.number.to_string(),
        step.name.clone(),
        step.routers.to_string(),
        step.lines_added.to_string(),
        step.lines_removed.to_string(),
        step.failed.to_string(),
        format!("{:.1}", step.apply_s),
        if step.settled == "yes" && step.settled_on == "plateau" {
            "plateau".to_string()
        } else {
            step.settled.to_string()
        },
        opt(step.settle_s, 1),
        opt(step.lab_cpu_s, 1),
        opt(step.peak_cpus, 2),
        step.sample_execs.to_string(),
        run.quiet_s.map_or(String::new(), |q| q.to_string()),
        opt(step.quiet_under_cpus, 2),
    ]
    .iter()
    .map(|f| field(f))
    .collect::<Vec<_>>()
    .join(",")
}

/// A CSV field, quoted if it needs to be.
fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// First line of `file` (without trailing `\r` / `\n`), if it exists and is
/// readable.
fn first_line(file: &std::path::Path) -> Option<String> {
    let f = File::open(file).ok()?;
    let mut line = String::new();
    let n = BufReader::new(f).read_line(&mut line).ok()?;
    (n > 0).then(|| line.trim_end_matches(['\r', '\n']).to_string())
}

/// Append `step` to the lab's log, with the header if the file is new. A
/// log with other columns (an older version's) is moved aside first.
pub fn append(lab: &Lab, run: &Run, step: &Step) -> Result<()> {
    let file = path(lab);
    fs::create_dir_all(file.parent().unwrap())
        .with_context(|| format!("creating {}", file.parent().unwrap().display()))?;
    let header = COLUMNS.join(",");
    // A file from an older version with other columns: keep it aside.
    if file.exists() && first_line(&file).as_deref() != Some(header.as_str()) {
        let old = file.with_extension(format!("{}.csv", run.started.replace(':', "")));
        fs::rename(&file, &old).with_context(|| format!("moving {}", file.display()))?;
        eprintln!(
            "note: {} had other columns; moved it to {}",
            file.display(),
            old.display()
        );
    }
    let new = !file.exists();
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .with_context(|| format!("opening {}", file.display()))?;
    let mut text = String::new();
    if new {
        text.push_str(&header);
        text.push('\n');
    }
    text.push_str(&line(run, step));
    text.push('\n');
    f.write_all(text.as_bytes())
        .with_context(|| format!("writing {}", file.display()))
}

/// The time now in UTC, as 2026-12-05T16:04:05Z.
pub fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    utc(secs)
}

/// Seconds since 1970 in UTC (days to date: Howard Hinnant's algorithm).
fn utc(secs: u64) -> String {
    let (days, rest) = ((secs / 86400) as i64, secs % 86400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_796_486_645), "2026-12-05T16:04:05Z");
    }

    #[test]
    fn appends_and_moves_old_logs() {
        let tmp = tempfile::tempdir().unwrap();
        let lab = Lab {
            root: tmp.path().join("t"),
            name: "t".into(),
            settings: Default::default(),
        };
        let run = Run {
            started: "2026-12-05T16:04:05Z".into(),
            sets: "isis".into(),
            vars: String::new(),
            batches: "plan".into(),
            only: String::new(),
            quiet_s: None,
        };
        fs::create_dir_all(lab.root.join(LOG_DIR)).unwrap();
        fs::write(path(&lab), "run,sets\nold,row\n").unwrap();
        append(&lab, &run, &Step::default()).unwrap();
        append(&lab, &run, &Step::default()).unwrap();
        let text = fs::read_to_string(path(&lab)).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert_eq!(text.lines().next(), Some(COLUMNS.join(",").as_str()));
        let old = lab
            .root
            .join(LOG_DIR)
            .join("routing-apply.2026-12-05T160405Z.csv");
        assert_eq!(fs::read_to_string(old).unwrap(), "run,sets\nold,row\n");
    }

    #[test]
    fn lines() {
        let run = Run {
            started: "2026-12-05T16:04:05Z".into(),
            sets: "isis + ebgp-overlay".into(),
            vars: "hello_multiplier=20 label=\"a, b\"".into(),
            batches: "plan".into(),
            only: "planes,pod1".into(),
            quiet_s: Some(40),
        };
        let step = Step {
            number: 2,
            name: "pod 1 inside".into(),
            routers: 32,
            lines_added: 1216,
            lines_removed: 32,
            failed: 0,
            apply_s: 1.04,
            settled: "yes",
            settled_on: "quiet",
            settle_s: Some(46.0),
            lab_cpu_s: Some(33.24),
            peak_cpus: Some(0.6),
            sample_execs: 160,
            quiet_under_cpus: Some(0.82),
        };
        assert_eq!(
            line(&run, &step),
            "2026-12-05T16:04:05Z,isis + ebgp-overlay,\"hello_multiplier=20 label=\"\"a, b\"\"\",\
             plan,\"planes,pod1\",2,pod 1 inside,32,1216,32,0,1.0,yes,46.0,33.2,0.60,160,40,0.82"
        );
        assert_eq!(line(&run, &step).split(',').count(), COLUMNS.len() + 2);
        let no_wait = Step {
            settled: "-",
            settled_on: "",
            settle_s: None,
            lab_cpu_s: None,
            peak_cpus: None,
            sample_execs: 0,
            quiet_under_cpus: None,
            ..step.clone()
        };
        assert!(line(&run, &no_wait).ends_with(",1.0,-,,,,0,40,"));
        let plateau = Step {
            settled_on: "plateau",
            ..step.clone()
        };
        assert!(line(&run, &plateau).contains(",1.0,plateau,46.0,"));
    }
}
