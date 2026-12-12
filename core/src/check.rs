//! `check`: compare a deployed lab with its build/ output.
//!
//! 1. Every interface that a router's frr.conf gives an IPv6 address
//!    (links and the loopback, `int lo`) is up and carries exactly that
//!    global address (compared as addresses, so 0133 and 133 are equal).
//! 2. Every link in topology.clab.yaml answers: the a-end pings the b-end's
//!    configured address. Every link has its own /64, so with no routing a
//!    reply proves the wiring. (No `ping -I`: busybox's is unreliable for
//!    IPv6.) Where the b-end has no address in its frr.conf (unnumbered
//!    links), the a-end pings the b-end's link-local address, scoped to its
//!    own interface (`fe80::...%eth01`): a reply proves the wiring the same
//!    way.
//!
//! Workloads (if any) are checked the same way, but their addresses come
//! from the plan in routers.json (link addresses, and the IPv6 loopback),
//! since kinds configure them in whatever way suits the image (a shell
//! script, an frr.conf, ...). The leaf pings the workload's planned
//! address, which proves both the wiring and that the kind's setup ran.
//!
//! Labs that change addressing on purpose will show up here as problems;
//! that is the point.

use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv6Addr;
use std::path::Path;

use anyhow::{Context, Result};

/// An IPv6 interface address: address and prefix length.
pub type V6 = (Ipv6Addr, u8);

/// A link end: (router, interface).
pub type End = (String, String);

/// Interface -> IPv6 addresses, from an frr.conf (`interface X` or the short
/// form `int X`). Interfaces with no IPv6 address are left out.
pub fn configured_addresses(frr_conf: &str) -> BTreeMap<String, Vec<V6>> {
    let mut out: BTreeMap<String, Vec<V6>> = BTreeMap::new();
    let mut iface: Option<String> = None;
    for line in frr_conf.lines() {
        let trimmed = line.trim();
        if let Some(rest) = line
            .strip_prefix("interface ")
            .or_else(|| line.strip_prefix("int "))
        {
            iface = rest.split_whitespace().next().map(str::to_string);
        } else if trimmed == "exit" || trimmed == "!" {
            iface = None;
        } else if let (Some(i), Some(a)) = (&iface, trimmed.strip_prefix("ipv6 address "))
            && let Some(v6) = parse_v6(a.trim())
        {
            out.entry(i.clone()).or_default().push(v6);
        }
    }
    out
}

fn parse_v6(s: &str) -> Option<V6> {
    let (addr, len) = s.split_once('/')?;
    Some((addr.parse().ok()?, len.parse().ok()?))
}

/// Each workload's planned addresses, from routers.json text: workload ->
/// interface -> addresses (its links, and `lo` with its IPv6 loopback).
pub fn planned_workload_addresses(
    routers_json: &str,
) -> Result<BTreeMap<String, BTreeMap<String, Vec<V6>>>> {
    let inv: serde_json::Value =
        serde_json::from_str(routers_json).context("routers.json is not JSON")?;
    let mut out = BTreeMap::new();
    let Some(list) = inv["workloads"].as_array() else {
        return Ok(out);
    };
    let addr = |v: &serde_json::Value| v.as_str().and_then(|a| a.parse::<Ipv6Addr>().ok());
    for w in list {
        let name = w["name"].as_str().context("workload without a name")?;
        let mut m: BTreeMap<String, Vec<V6>> = BTreeMap::new();
        if let Some(a) = addr(&w["loopback_v6"]) {
            m.entry("lo".to_string()).or_default().push((a, 128));
        }
        for i in w["interfaces"].as_array().into_iter().flatten() {
            if let (Some(n), Some(a), Some(l)) = (
                i["name"].as_str(),
                addr(&i["ipv6"]),
                i["prefix_len"].as_u64(),
            ) {
                m.entry(n.to_string()).or_default().push((a, l as u8));
            }
        }
        out.insert(name.to_string(), m);
    }
    Ok(out)
}

/// Links from a topology.clab.yaml written by build.
pub fn topology_links(yaml: &str) -> Vec<(End, End)> {
    yaml.lines()
        .filter_map(|l| l.trim().strip_prefix("- endpoints: "))
        .filter_map(|e| {
            let ends: Vec<End> = e
                .trim_matches(|c| c == '[' || c == ']')
                .split(',')
                .filter_map(|s| s.trim().trim_matches('"').split_once(':'))
                .map(|(r, i)| (r.to_string(), i.to_string()))
                .collect();
            match <[End; 2]>::try_from(ends) {
                Ok([a, b]) => Some((a, b)),
                Err(_) => None,
            }
        })
        .collect()
}

/// The lab name from a topology.clab.yaml (`name:` line).
pub fn topology_name(yaml: &str) -> Option<String> {
    yaml.lines()
        .find_map(|l| l.strip_prefix("name: "))
        .map(|n| n.trim().to_string())
}

/// What a container reports about one interface.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Seen {
    pub up: bool,
    /// Global IPv6 addresses that are no longer tentative.
    pub global: Vec<V6>,
    /// Its IPv6 link-local address, once no longer tentative.
    pub link_local: Option<Ipv6Addr>,
}

/// What a container reports: interface -> what it has.
pub type Observed = BTreeMap<String, Seen>;

/// The `ip` commands parse_ip_output reads, in one script.
pub const IP_SCRIPT: &str = "ip -o link; echo ---; ip -o -6 addr show scope global; \
                             echo ---; ip -o -6 addr show scope link";

/// Parse IP_SCRIPT's output: `ip -o link`, then global IPv6 addresses,
/// then link-local ones, separated by `---` lines.
pub fn parse_ip_output(text: &str) -> Observed {
    let mut out: Observed = BTreeMap::new();
    let mut parts = text.split("\n---\n");
    let links = parts.next().unwrap_or("");
    let global = parts.next().unwrap_or("");
    let link_local = parts.next().unwrap_or("");
    for line in links.lines() {
        // "12: eth01@if758: <BROADCAST,...,UP,LOWER_UP> mtu ... state UP ..."
        let mut parts = line.split_whitespace();
        let Some(name) = parts.nth(1) else { continue };
        let name = name.trim_end_matches(':');
        let name = name.split('@').next().unwrap_or(name).to_string();
        // The loopback's state is UNKNOWN: go by its flags instead.
        let flags = line
            .split_once('<')
            .and_then(|(_, f)| f.split_once('>'))
            .map(|(f, _)| f.split(',').collect::<Vec<_>>())
            .unwrap_or_default();
        let up =
            line.contains(" state UP ") || (flags.contains(&"UP") && flags.contains(&"LOWER_UP"));
        out.insert(
            name,
            Seen {
                up,
                ..Default::default()
            },
        );
    }
    // "12: eth01    inet6 3fff:1:133:101::101/64 scope global ..."
    for (text, is_global) in [(global, true), (link_local, false)] {
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 4 || f[2] != "inet6" || line.contains("tentative") {
                continue;
            }
            if let (Some(entry), Some(v6)) = (out.get_mut(f[1]), parse_v6(f[3])) {
                if is_global {
                    entry.global.push(v6);
                } else {
                    entry.link_local.get_or_insert(v6.0);
                }
            }
        }
    }
    out
}

/// How a link is pinged: the b-end's configured address, or (no address
/// configured there) its link-local address scoped to the a-end's
/// interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Configured(Ipv6Addr),
    LinkLocal(Ipv6Addr),
}

impl Target {
    /// The address as `ping` takes it, from the a-end's interface `iface`.
    pub fn ping_address(&self, iface: &str) -> String {
        match self {
            Target::Configured(a) => a.to_string(),
            Target::LinkLocal(a) => format!("{a}%{iface}"),
        }
    }
}

use crate::docker::{PARALLEL, parallel};
use crate::inventory::container_name as container;

fn exec(lab: &str, router: &str, script: &str, timeout: std::time::Duration) -> Result<String> {
    crate::docker::exec(&container(lab, router), script, timeout)
}

#[derive(Debug, Default)]
pub struct Report {
    pub interfaces_ok: usize,
    pub links_ok: usize,
    pub links_total: usize,
    /// Links pinged over link-local addresses (no address configured at
    /// the far end).
    pub links_link_local: usize,
    /// Workloads checked (addresses from routers.json).
    pub workloads: usize,
    pub problems: Vec<String>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }

    pub fn summary(&self) -> String {
        let mut s = format!("interfaces: {} ok", self.interfaces_ok);
        if self.workloads > 0 {
            s += &format!(" (with {} workloads)", self.workloads);
        }
        s += &format!("\nlinks: {} of {} answer", self.links_ok, self.links_total);
        if self.links_link_local > 0 {
            s += &format!(
                " ({} over link-local: no address configured)",
                self.links_link_local
            );
        }
        s
    }
}

/// Check the deployed lab built in `build_dir`.
pub fn check(build_dir: &Path) -> Result<Report> {
    let topo_file = build_dir.join(crate::clab::TOPOLOGY_FILE);
    let yaml = fs::read_to_string(&topo_file)
        .with_context(|| format!("reading {}", topo_file.display()))?;
    let lab = topology_name(&yaml).context("topology file has no name")?;
    let links = topology_links(&yaml);

    let mut routers: Vec<String> = fs::read_dir(build_dir.join("configs"))
        .with_context(|| format!("reading {}/configs", build_dir.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    routers.sort();

    let mut wanted: BTreeMap<String, BTreeMap<String, Vec<V6>>> = BTreeMap::new();
    for r in &routers {
        let path = build_dir.join("configs").join(r).join("frr.conf");
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        wanted.insert(r.clone(), configured_addresses(&text));
    }
    // Workloads: planned addresses (routers.json).
    let inv_file = build_dir.join(crate::inventory::INVENTORY_FILE);
    let workloads = match fs::read_to_string(&inv_file) {
        Ok(text) => planned_workload_addresses(&text)
            .with_context(|| format!("in {}", inv_file.display()))?,
        Err(_) => BTreeMap::new(),
    };
    let workload_count = workloads.len();
    for (w, m) in workloads {
        routers.push(w.clone());
        wanted.insert(w, m);
    }

    let mut report = Report {
        links_total: links.len(),
        workloads: workload_count,
        ..Default::default()
    };

    // First what every router has (link-local addresses are only known
    // once the lab runs), then the pings.
    let observed: Vec<Result<Observed>> = parallel(&routers, PARALLEL, |r| {
        Ok(parse_ip_output(&exec(
            &lab,
            r,
            IP_SCRIPT,
            crate::docker::SHOW_TIMEOUT,
        )?))
    });
    let mut seen: BTreeMap<&str, Observed> = BTreeMap::new();
    for (r, o) in routers.iter().zip(observed) {
        let observed = match o {
            Ok(obs) => obs,
            Err(e) => {
                report.problems.push(format!("{r}: {e:#}"));
                continue;
            }
        };
        for (iface, want) in &wanted[r] {
            let mut want_sorted = want.clone();
            want_sorted.sort();
            match observed.get(iface) {
                Some(Seen {
                    up: true, global, ..
                }) if {
                    let mut got = global.clone();
                    got.sort();
                    got == want_sorted
                } =>
                {
                    report.interfaces_ok += 1;
                }
                Some(Seen { up, global, .. }) => report.problems.push(format!(
                    "{r} {iface}: want{} up; have {}{}",
                    want.iter()
                        .map(|(a, l)| format!(" {a}/{l}"))
                        .collect::<String>(),
                    if *up { "up" } else { "down" },
                    global
                        .iter()
                        .map(|(a, l)| format!(" {a}/{l}"))
                        .collect::<String>()
                )),
                None => report
                    .problems
                    .push(format!("{r} {iface}: interface missing")),
            }
        }
        seen.insert(r.as_str(), observed);
    }

    // Ping targets per router: the a-end pings the b-end.
    let mut targets: BTreeMap<&str, Vec<(&End, &End, Target)>> = BTreeMap::new();
    for (a, b) in &links {
        let target = match wanted
            .get(&b.0)
            .and_then(|m| m.get(&b.1))
            .and_then(|v| v.first())
        {
            Some((addr, _)) => Target::Configured(*addr),
            None => match seen
                .get(b.0.as_str())
                .and_then(|o| o.get(&b.1))
                .and_then(|s| s.link_local)
            {
                Some(ll) => {
                    report.links_link_local += 1;
                    Target::LinkLocal(ll)
                }
                None => {
                    report.problems.push(format!(
                        "link {}:{} -> {}:{}: no address configured at the far end, \
                         and it has no link-local address",
                        a.0, a.1, b.0, b.1
                    ));
                    continue;
                }
            },
        };
        targets
            .entry(a.0.as_str())
            .or_default()
            .push((a, b, target));
    }

    let pingers: Vec<&str> = targets.keys().copied().collect();
    let answers = parallel(&pingers, PARALLEL, |r| -> Result<Vec<bool>> {
        let mut script = String::new();
        for (a, _, target) in &targets[r] {
            let addr = target.ping_address(&a.1);
            script += &format!(
                "if ping -6 -c1 -W2 {addr} >/dev/null 2>&1 || ping -6 -c1 -W2 {addr} >/dev/null 2>&1; \
                 then echo ok; else echo fail; fi\n"
            );
        }
        // Each failing link can take up to 2 x 2 s; scale timeout so a router
        // with many settling links isn't cut off early.
        let timeout = crate::docker::SHOW_TIMEOUT.max(std::time::Duration::from_secs(
            targets[r].len() as u64 * 5 + 10,
        ));
        Ok(exec(&lab, r, &script, timeout)?
            .lines()
            .map(|l| l == "ok")
            .collect())
    });
    for (r, answers) in pingers.iter().zip(answers) {
        let answers = match answers {
            Ok(a) => a,
            Err(e) => {
                report
                    .problems
                    .push(format!("{r}: ping check failed: {e:#}"));
                continue;
            }
        };
        for ((a, b, target), ok) in targets[r]
            .iter()
            .zip(answers.iter().chain(std::iter::repeat(&false)))
        {
            if *ok {
                report.links_ok += 1;
            } else {
                report.problems.push(format!(
                    "link {}:{} -> {}:{} ({}): no answer",
                    a.0,
                    a.1,
                    b.0,
                    b.1,
                    target.ping_address(&a.1)
                ));
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frr_conf_addresses() {
        let conf = "frr defaults datacenter\n!\ninterface eth01 vrf default\n description x\n \
                    ipv6 address 3fff:1:0133:0101::0101/64\n \
                    ipv6 address 3fff:1:0133:0101::2/64\n!\ninterface eth02\n \
                    ip address 10.0.0.1/31\nexit\n!\nint lo\n ipv6 address 3fff:10:10:0101::0101/128\nexit\n";
        let m = configured_addresses(conf);
        assert_eq!(m.len(), 2);
        assert_eq!(m["lo"], vec![("3fff:10:10:101::101".parse().unwrap(), 128)]);
        assert_eq!(
            m["eth01"],
            vec![
                ("3fff:1:133:101::101".parse().unwrap(), 64),
                ("3fff:1:133:101::2".parse().unwrap(), 64),
            ],
            "padded and unpadded forms are the same address, multiple addresses kept"
        );
    }

    #[test]
    fn workload_plan() {
        let json = r#"{"routers": [], "workloads": [{"name": "wk01100",
            "loopback_v6": "3fff:12:12:01:100::100",
            "interfaces": [{"name": "eth01", "ipv6": "3fff:3:0101:17::1:100", "prefix_len": 64}]}]}"#;
        let m = planned_workload_addresses(json).unwrap();
        let w = &m["wk01100"];
        assert_eq!(
            w["lo"],
            vec![("3fff:12:12:1:100::100".parse().unwrap(), 128)]
        );
        assert_eq!(
            w["eth01"],
            vec![("3fff:3:101:17::1:100".parse().unwrap(), 64)]
        );
        // Labs built before workloads existed have no list.
        assert!(
            planned_workload_addresses(r#"{"routers": []}"#)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn yaml_links_and_name() {
        let y = "name: t2\ntopology:\n  links:\n    - endpoints: [\"le0101:eth01\", \"sp0133:eth01\"]\n";
        assert_eq!(topology_name(y).as_deref(), Some("t2"));
        assert_eq!(
            topology_links(y),
            vec![(
                ("le0101".into(), "eth01".into()),
                ("sp0133".into(), "eth01".into())
            )]
        );
    }

    #[test]
    fn ip_output() {
        let text = "\
1: lo: <LOOPBACK,UP,LOWER_UP> mtu 65536 qdisc noqueue state UNKNOWN mode DEFAULT
11: eth00@if756: <NO-CARRIER,BROADCAST,MULTICAST,UP> mtu 9500 qdisc noqueue state DOWN mode DEFAULT
12: eth01@if758: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9500 qdisc noqueue state UP mode DEFAULT
13: eth02@if760: <BROADCAST,MULTICAST> mtu 9500 qdisc noop state DOWN mode DEFAULT
---
1: lo    inet6 3fff:10:10:101::101/128 scope global \\       valid_lft forever
12: eth01    inet6 3fff:1:133:101::101/64 scope global \\       valid_lft forever
13: eth02    inet6 3fff:1:134:101::101/64 scope global tentative \\       valid_lft forever
---
12: eth01    inet6 fe80::a8c1:abff:fe14:e00d/64 scope link \\       valid_lft forever
13: eth02    inet6 fe80::a8c1:abff:fe14:e00e/64 scope link tentative \\       valid_lft forever
";
        let o = parse_ip_output(text);
        assert_eq!(
            o["eth01"],
            Seen {
                up: true,
                global: vec![("3fff:1:133:101::101".parse().unwrap(), 64)],
                link_local: Some("fe80::a8c1:abff:fe14:e00d".parse().unwrap()),
            }
        );
        assert_eq!(
            o["eth02"],
            Seen::default(),
            "tentative addresses don't count"
        );
        assert!(o["lo"].up, "loopback: state UNKNOWN, flags UP");
        assert_eq!(o["lo"].global.len(), 1);
        assert!(!o["eth00"].up, "no carrier");
    }

    #[test]
    fn ping_addresses() {
        let ll = Target::LinkLocal("fe80::1".parse().unwrap());
        assert_eq!(ll.ping_address("eth01"), "fe80::1%eth01");
        let c = Target::Configured("3fff:1:133:101::133".parse().unwrap());
        assert_eq!(c.ping_address("eth01"), "3fff:1:133:101::133");
    }
}
