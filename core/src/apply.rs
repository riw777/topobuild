//! `routing apply`: put rendered routing configs on a running
//! lab's routers with FRR's frr-reload.py.
//!
//! In each router (one `docker exec`, config on stdin):
//! 1. the full config goes to /tmp/topobuild/frr.conf, beside copies of
//!    vtysh.conf and daemons;
//! 2. `frr-reload.py --test` lists what will change (for the report);
//! 3. `frr-reload.py --reload --confdir /tmp/topobuild` applies it. With
//!    the file at <confdir>/frr.conf, frr-reload.py doesn't run vtysh's
//!    `write` (which would fail: /etc/frr/frr.conf is mounted read-only);
//! 4. `--test` again: anything still listed is written differently from
//!    how FRR shows it, and would be changed again on every apply.
//!
//! Changes are runtime only: a restarted router comes back with its base
//! config.

use anyhow::{Context, Result, bail};

use crate::docker::{self, PARALLEL};
use crate::routing::Rendered;

/// Script run in each router; the full config arrives on stdin.
const SCRIPT: &str = r#"
d=/tmp/topobuild
r=/usr/lib/frr/frr-reload.py
mkdir -p $d && cp /etc/frr/vtysh.conf /etc/frr/daemons $d/ && cat > $d/frr.conf || exit 1
echo @@before
$r --test --confdir $d $d/frr.conf 2>&1
echo @@reload
$r --reload --confdir $d $d/frr.conf 2>&1
echo "@@status $?"
echo @@after
$r --test --confdir $d $d/frr.conf 2>&1
echo "@@after_status $?"
exit 0
"#;

/// Script that only asks frr-reload.py what would change.
const TEST_SCRIPT: &str = r#"
d=/tmp/topobuild
mkdir -p $d && cp /etc/frr/vtysh.conf /etc/frr/daemons $d/ && cat > $d/frr.conf || exit 1
/usr/lib/frr/frr-reload.py --test --confdir $d $d/frr.conf 2>&1
"#;

/// Lines frr-reload.py always lists although nothing differs: FRR doesn't
/// show `ipv6 forwarding` when it is on.
const ALWAYS_LISTED: [&str; 1] = ["ipv6 forwarding"];

/// What frr-reload.py --test says would change.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Configuration lines to add or remove (context lines and `exit`
    /// that frr-reload.py prints around them are not counted).
    pub add: Vec<String>,
    pub delete: Vec<String>,
    /// ERROR lines from frr-reload.py's log.
    pub errors: Vec<String>,
}

impl Plan {
    /// Read frr-reload.py --test output.
    pub fn parse(text: &str) -> Plan {
        let mut plan = Plan::default();
        let mut section: Option<bool> = None; // Some(true) = add
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_end();
            if is_log_line(t) {
                if t.contains("ERROR") {
                    plan.errors.push(log_message(t));
                }
                continue;
            }
            match t {
                "Lines To Delete" => section = Some(false),
                "Lines To Add" => section = Some(true),
                _ if t.is_empty() || t.starts_with("===") => {}
                _ if t.trim_start().starts_with("exit") => {}
                _ => {
                    let Some(add) = section else { continue };
                    // A line followed by a more indented one is only the
                    // context (`interface eth01`, ` address-family ...`).
                    let indent = |l: &str| l.len() - l.trim_start().len();
                    let deeper = lines.get(i + 1).is_some_and(|n| {
                        !n.trim().is_empty()
                            && !n.trim().starts_with("exit")
                            && indent(n) > indent(t)
                    });
                    if deeper {
                        continue;
                    }
                    let entry = t.trim().to_string();
                    if add {
                        plan.add.push(entry)
                    } else {
                        plan.delete.push(entry)
                    }
                }
            }
        }
        plan
    }

    /// Lines left once those always listed are taken out.
    fn real_differences(&self) -> Vec<&str> {
        self.add
            .iter()
            .chain(&self.delete)
            .map(String::as_str)
            .filter(|l| !ALWAYS_LISTED.contains(l))
            .collect()
    }
}

/// frr-reload.py's log lines start with a date: "2026-12-05 15:54:43,253 ...".
fn is_log_line(l: &str) -> bool {
    let b = l.as_bytes();
    b.len() > 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[7] == b'-'
}

fn log_message(l: &str) -> String {
    match l.split_once("ERROR") {
        Some((_, m)) => m
            .trim_start_matches(|c: char| {
                c == ':'
                    || c.is_whitespace()
                    || c == '\u{1b}'
                    || c == '['
                    || c.is_ascii_digit()
                    || c == 'm'
            })
            .to_string(),
        None => l.to_string(),
    }
}

/// Outcome for one router.
#[derive(Debug)]
pub struct RouterResult {
    pub router: String,
    pub added: usize,
    pub deleted: usize,
    /// Why the apply failed, if it did.
    pub failure: Option<String>,
    /// frr-reload.py exited with an error, but the router's config now
    /// matches. It happens when removing a section: frr-reload.py also
    /// tries to remove lines that went with it (`no isis network
    /// point-to-point` after `no ipv6 router isis`), and those fail.
    pub reload_complained: bool,
    /// Lines still different after the reload.
    pub leftovers: Vec<String>,
}

fn section<'a>(out: &'a str, start: &str, end: Option<&str>) -> &'a str {
    let Some(i) = out.find(start) else { return "" };
    let rest = &out[i + start.len()..];
    match end.and_then(|e| rest.find(e)) {
        Some(j) => &rest[..j],
        None => rest,
    }
}

/// Read the script's output for one router.
pub fn result_from_output(router: &str, out: &str) -> RouterResult {
    let before = Plan::parse(section(out, "@@before", Some("@@reload")));
    let reload = section(out, "@@reload", Some("@@status"));
    let status = section(out, "@@status", Some("@@after")).trim().to_string();
    let after_raw = section(out, "@@after", Some("@@after_status"));
    let after = Plan::parse(after_raw);
    let after_status = section(out, "@@after_status", None).trim();
    let after_failed = !after_status.is_empty() && after_status != "0";

    let leftovers: Vec<String> = after
        .real_differences()
        .into_iter()
        .map(str::to_string)
        .collect();
    let reload_ok = status == "0";
    let mut failure = None;
    if !before.errors.is_empty() {
        failure = Some(format!("config rejected: {}", before.errors.join("; ")));
    } else if !after.errors.is_empty() || after_failed || (!reload_ok && !leftovers.is_empty()) {
        // The reload went wrong and the config doesn't match (or the post-reload check failed): show why.
        let why: Vec<&str> = reload
            .lines()
            .chain(after_raw.lines())
            .filter(|l| {
                l.contains("failed")
                    || l.contains("Error")
                    || l.contains("Exception")
                    || l.contains("not found")
            })
            .take(3)
            .collect();
        let code = if !status.is_empty() && status != "0" {
            status.as_str()
        } else if after_failed {
            after_status
        } else {
            "unknown"
        };
        failure = Some(format!(
            "frr-reload.py failed (status {code}): {}",
            if why.is_empty() {
                "no reason given".to_string()
            } else {
                why.join(" | ")
            }
        ));
    }
    RouterResult {
        router: router.to_string(),
        added: before
            .add
            .iter()
            .filter(|l| !ALWAYS_LISTED.contains(&l.as_str()))
            .count(),
        deleted: before.delete.len(),
        reload_complained: !reload_ok && failure.is_none(),
        failure,
        leftovers,
    }
}

/// Fail if any router in `rendered` isn't running.
pub fn check_running(lab_name: &str, rendered: &[Rendered]) -> Result<()> {
    let running = docker::running_containers(lab_name)?;
    let missing: Vec<&str> = rendered
        .iter()
        .filter(|r| !running.contains(&r.container))
        .map(|r| r.router.as_str())
        .collect();
    if !missing.is_empty() {
        let n = missing.len();
        let some: Vec<&str> = missing.into_iter().take(5).collect();
        bail!(
            "{n} of {} routers are not running (e.g. {}); deploy the lab first",
            rendered.len(),
            some.join(", ")
        );
    }
    Ok(())
}

/// Apply `rendered` to the lab's running routers, PARALLEL at a time.
/// Fails before touching anything if a router isn't running.
pub fn apply(lab_name: &str, rendered: &[Rendered]) -> Result<Vec<RouterResult>> {
    check_running(lab_name, rendered)?;
    Ok(docker::parallel(
        rendered,
        PARALLEL,
        |r| match docker::exec_with_input(&r.container, SCRIPT, &r.text, docker::RELOAD_TIMEOUT)
            .with_context(|| format!("applying to {}", r.router))
        {
            Ok(out) => result_from_output(&r.router, &out),
            Err(e) => RouterResult {
                router: r.router.clone(),
                added: 0,
                deleted: 0,
                reload_complained: false,
                failure: Some(format!("{e:#}")),
                leftovers: Vec::new(),
            },
        },
    ))
}

/// For each of `rendered`, whether the router's running config differs
/// from it (`frr-reload.py --test` only; nothing changes). A router that
/// can't be asked, or whose config would be rejected, counts as differing:
/// the apply reports why.
pub fn differs(rendered: &[Rendered]) -> Vec<bool> {
    docker::parallel(rendered, PARALLEL, |r| {
        match docker::exec_with_input(&r.container, TEST_SCRIPT, &r.text, docker::SHOW_TIMEOUT) {
            Ok(out) => {
                let plan = Plan::parse(&out);
                !plan.errors.is_empty() || !plan.real_differences().is_empty()
            }
            Err(_) => true,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "\
2026-12-05 15:54:43,253  INFO: Loading Config object from file /tmp/new.conf

Lines To Delete
===============
no hostname ccbf95a09c41
router isis labnet
 no lsp-timers gen-interval 5 refresh-interval 900 max-lifetime 1200
exit

Lines To Add
============
interface eth01
 ipv6 router isis labnet
exit
interface eth01
 isis network point-to-point
exit
router bgp 65003.1010 as-notation dot
 address-family ipv6 unicast
  network 3fff:10:10:101::101/128
 exit-address-family
exit
hostname fa0101
ipv6 forwarding
";

    #[test]
    fn parses_plan() {
        let p = Plan::parse(PLAN);
        assert_eq!(
            p.delete,
            [
                "no hostname ccbf95a09c41",
                "no lsp-timers gen-interval 5 refresh-interval 900 max-lifetime 1200"
            ]
        );
        assert_eq!(
            p.add,
            [
                "ipv6 router isis labnet",
                "isis network point-to-point",
                "network 3fff:10:10:101::101/128",
                "hostname fa0101",
                "ipv6 forwarding"
            ]
        );
        assert!(p.errors.is_empty());
        assert_eq!(p.real_differences().len(), 6, "ipv6 forwarding is ignored");
        assert_eq!(Plan::parse("").add.len(), 0);
    }

    #[test]
    fn reads_router_output() {
        let ok = "@@before\nLines To Add\n============\ninterface eth01\n ipv6 router isis labnet\nexit\nipv6 forwarding\n\
                  @@reload\n2026-12-05 15:54:43,253  INFO: x\n@@status 0\n@@after\nLines To Add\n============\nipv6 forwarding\n";
        let r = result_from_output("le0101", ok);
        assert_eq!((r.added, r.deleted), (1, 0));
        assert!(r.failure.is_none() && r.leftovers.is_empty(), "{r:?}");

        let rejected = "@@before\n2026-12-05 15:54:43,262 \u{1b}[91m  ERROR\u{1b}[0m: vtysh failed to process new configuration\n\
                        @@reload\nTraceback\nVtyshException: boom\n@@status 1\n@@after\n";
        let r = result_from_output("le0101", rejected);
        let f = r.failure.unwrap();
        assert!(f.contains("rejected") && f.contains("vtysh failed"), "{f}");

        // Failed and the config doesn't match: a failure.
        let failed = "@@before\n@@reload\nTraceback\nVtyshException: boom\n@@status 1\n\
                      @@after\nLines To Add\n============\nrouter isis labnet\n net 49.0001.0010.0010.0101.00\nexit\n";
        let f = result_from_output("x", failed).failure.unwrap();
        assert!(f.contains("status 1") && f.contains("Exception"), "{f}");

        // Failed, but the config matches afterwards: not a failure.
        let complained = "@@before\nLines To Delete\n===============\nrouter isis labnet\nexit\n@@reload\n\
                          \"interface eth01 --  no isis network point-to-point -- exit\" we failed to remove this command\n\
                          @@status 1\n@@after\nLines To Add\n============\nipv6 forwarding\n";
        let r = result_from_output("x", complained);
        assert!(r.failure.is_none() && r.reload_complained, "{r:?}");

        let leftover = "@@before\n@@reload\n@@status 0\n@@after\nLines To Add\n============\nrouter isis labnet\n lsp-gen-interval 5\nexit\n@@after_status 0\n";
        assert_eq!(
            result_from_output("x", leftover).leftovers,
            ["lsp-gen-interval 5"]
        );

        // Missing binary / crash without timestamped ERROR log lines is still caught.
        let missing = "@@before\nsh: /usr/lib/frr/frr-reload.py: not found\n\
                       @@reload\nsh: /usr/lib/frr/frr-reload.py: not found\n@@status 127\n\
                       @@after\nsh: /usr/lib/frr/frr-reload.py: not found\n@@after_status 127\n";
        let f = result_from_output("x", missing).failure.unwrap();
        assert!(f.contains("status 127") && f.contains("not found"), "{f}");
    }
}
