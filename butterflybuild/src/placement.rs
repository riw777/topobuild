//! Workload placement: where the butterfly puts the workloads described
//! by rules in the lab's optional workloads.yaml (see docs/butterflybuild.md, "Workloads";
//! naming and addressing in definitions.txt).
//!
//! Each rule says what kind of workload, how many, on which leaves, and
//! whether each one hangs off one leaf or a leaf pair. Rules are placed in
//! file order: each workload takes the next free workload port (17-32) on
//! its leaf, or the lowest port free on both leaves of a pair. Numbers are
//! then given per pod from 100, in leaf and port order, not rule order, so
//! the same file always gives the same names and addresses, and a change
//! renumbers only the workloads after it in the same pod.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::sizing::{LEAVES_PER_POD, PORTS, Sizing};
use crate::topology::NodeId;
use topocore::lab::Lab;
use topocore::workloads::{KIND_FILE, WORKLOADS_DIR, WORKLOADS_FILE};

/// First workload number in each pod (numbers are always three digits).
pub const FIRST_NUMBER: u32 = 100;

/// Leaf ports for workloads: 17-32 (1-16 face the spines).
pub const FIRST_PORT: u32 = 17;

/// Read the lab's workloads.yaml (if it has one) and place its workloads
/// in a lab of `sizing`. Every kind named must have a folder with
/// kind.yaml; all missing ones are reported together.
pub fn place_workloads(lab: &Lab, sizing: &Sizing) -> Result<Vec<Workload>> {
    let file = lab.root.join(WORKLOADS_FILE);
    if !file.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let rules = parse(&text).with_context(|| format!("in {}", file.display()))?;
    let placed = place(&rules, sizing)?;
    let mut missing: Vec<&str> = rules
        .iter()
        .map(|r| r.kind.as_str())
        .filter(|k| !lab.kinds_dir().join(k).join(KIND_FILE).is_file())
        .collect();
    missing.sort();
    missing.dedup();
    if !missing.is_empty() {
        bail!(
            "{} names kinds with no {}/<kind>/{KIND_FILE}: {}",
            WORKLOADS_FILE,
            WORKLOADS_DIR,
            missing.join(", ")
        );
    }
    let mut sets: Vec<&str> = rules.iter().filter_map(|r| r.routes.as_deref()).collect();
    sets.sort();
    sets.dedup();
    for set in sets {
        lab.route_file(set)?;
    }
    Ok(placed)
}

/// One rule in workloads.yaml.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Kind of workload: a folder of templates in the lab's workloads/.
    pub kind: String,
    /// How many on each leaf picked (or each leaf pair, with `attach: pair`).
    #[serde(default = "one")]
    pub count: u32,
    /// Which leaves: `all`, `podN`, `podN-M` or leaf names (`le0101`), one
    /// or a list. Default: all.
    #[serde(default)]
    pub leaves: Leaves,
    #[serde(default)]
    pub attach: Attach,
    /// Static route set for every workload this rule places: a file in the
    /// lab's routes/ (`customers` -> routes/customers.conf or .conf.j2).
    #[serde(default)]
    pub routes: Option<String>,
}

fn one() -> u32 {
    1
}

/// `leaves:` as written: one selection or a list of them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Leaves {
    One(String),
    Many(Vec<String>),
}

impl Default for Leaves {
    fn default() -> Self {
        Leaves::One("all".into())
    }
}

impl Leaves {
    fn picks(&self) -> Result<Vec<Pick>> {
        let words: Vec<&str> = match self {
            Leaves::One(s) => s.split(',').collect(),
            Leaves::Many(v) => v.iter().flat_map(|s| s.split(',')).collect(),
        };
        words.iter().map(|w| w.trim().parse()).collect()
    }
}

/// How a workload is attached.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Attach {
    /// One link, to one leaf.
    #[default]
    Single,
    /// Dual-homed: one link to each leaf of a pair (le01 + le02, le03 +
    /// le04, ... in the same pod).
    Pair,
}

/// One selection in `leaves:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    All,
    /// Pods a to b, inclusive.
    Pods(u32, u32),
    /// One leaf: pod and leaf number.
    Leaf(u32, u32),
}

impl FromStr for Pick {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let bad = || {
            anyhow::anyhow!(
                "{s:?} is not a leaf selection (use all, podN, podN-M or a leaf name like le0101)"
            )
        };
        if s == "all" {
            return Ok(Pick::All);
        }
        if let Some(rest) = s.strip_prefix("pod") {
            let (a, b) = rest.split_once('-').unwrap_or((rest, rest));
            let (a, b): (u32, u32) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
            if a == 0 || b < a {
                return Err(bad());
            }
            return Ok(Pick::Pods(a, b));
        }
        if let Some(id) = s.strip_prefix("le")
            && id.len() == 4
            && id.chars().all(|c| c.is_ascii_digit())
        {
            let (pod, n) = (
                id[..2].parse().map_err(|_| bad())?,
                id[2..].parse().map_err(|_| bad())?,
            );
            return Ok(Pick::Leaf(pod, n));
        }
        Err(bad())
    }
}

impl Pick {
    fn picks(&self, leaf: NodeId) -> bool {
        match *self {
            Pick::All => true,
            Pick::Pods(a, b) => (a..=b).contains(&leaf.group),
            Pick::Leaf(pod, n) => leaf.group == pod && leaf.number == n,
        }
    }

    /// Refuse selections outside the lab.
    fn check(&self, sizing: &Sizing) -> Result<()> {
        let pods = sizing.pods;
        match *self {
            Pick::All => Ok(()),
            Pick::Pods(_, b) if b > pods => bail!("pod {b} is not in this {pods}-pod lab"),
            Pick::Leaf(pod, _) if pod == 0 || pod > pods => {
                bail!("pod {pod} is not in this {pods}-pod lab")
            }
            Pick::Leaf(_, n) if n == 0 || n > LEAVES_PER_POD => {
                bail!("leaf numbers are 1-{LEAVES_PER_POD}")
            }
            _ => Ok(()),
        }
    }
}

/// One link of a workload: the leaf and its port. The workload's own port
/// is the link's position (eth01, eth02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attachment {
    pub leaf: NodeId,
    pub leaf_port: u32,
}

/// A placed workload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workload {
    /// Role::Workload, pod, number (100-999).
    pub id: NodeId,
    pub kind: String,
    /// One link, or two for a leaf pair.
    pub links: Vec<Attachment>,
    /// Static route set from its rule, if any.
    pub routes: Option<String>,
}

/// Read workloads.yaml text: a list of rules (an empty file means none).
pub fn parse(text: &str) -> Result<Vec<Rule>> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let rules: Option<Vec<Rule>> = serde_norway::from_str(text)
        .context("workloads.yaml must be a list of rules (kind, count, leaves, attach)")?;
    Ok(rules.unwrap_or_default())
}

/// Kind and route set names become file names: letters, digits, - and _
/// only.
fn check_name(what: &str, name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("{what} {name:?}: use letters, digits, '-' and '_' only");
    }
    Ok(())
}

/// Place every rule's workloads in a lab of `sizing`, and number them.
/// Returned in pod, then number order.
pub fn place(rules: &[Rule], sizing: &Sizing) -> Result<Vec<Workload>> {
    let leaves: Vec<NodeId> = (1..=sizing.pods)
        .flat_map(|pod| (1..=LEAVES_PER_POD).map(move |n| NodeId::leaf(pod, n)))
        .collect();
    let mut used: BTreeMap<NodeId, BTreeSet<u32>> = BTreeMap::new();
    let free = |used: &BTreeMap<NodeId, BTreeSet<u32>>, leaf: NodeId, port: u32| {
        used.get(&leaf).is_none_or(|u| !u.contains(&port))
    };
    // (rule index, links), numbered below.
    let mut placed: Vec<(usize, Vec<Attachment>)> = Vec::new();

    for (i, rule) in rules.iter().enumerate() {
        let at = || format!("workloads.yaml, rule {} ({})", i + 1, rule.kind);
        check_name("kind", &rule.kind).with_context(at)?;
        if let Some(r) = &rule.routes {
            check_name("routes", r).with_context(at)?;
        }
        if rule.count == 0 {
            bail!("{}: count must be at least 1", at());
        }
        let picks = rule.leaves.picks().with_context(at)?;
        for p in &picks {
            p.check(sizing).with_context(at)?;
        }
        let picked: Vec<NodeId> = leaves
            .iter()
            .copied()
            .filter(|l| picks.iter().any(|p| p.picks(*l)))
            .collect();
        if picked.is_empty() {
            bail!("{}: no leaves picked", at());
        }
        // Each leaf, or each pair with a leaf picked (first leaf odd).
        let groups: Vec<Vec<NodeId>> = match rule.attach {
            Attach::Single => picked.iter().map(|l| vec![*l]).collect(),
            Attach::Pair => {
                let firsts: BTreeSet<NodeId> = picked
                    .iter()
                    .map(|l| NodeId::leaf(l.group, l.number - (l.number + 1) % 2))
                    .collect();
                firsts
                    .into_iter()
                    .map(|f| vec![f, NodeId::leaf(f.group, f.number + 1)])
                    .collect()
            }
        };
        for group in groups {
            for _ in 0..rule.count {
                let Some(port) =
                    (FIRST_PORT..=PORTS).find(|p| group.iter().all(|l| free(&used, *l, *p)))
                else {
                    let names: Vec<String> = group.iter().map(|l| l.name()).collect();
                    bail!(
                        "{}: no free workload port on {} (ports {FIRST_PORT}-{PORTS}{})",
                        at(),
                        names.join(" and "),
                        if group.len() > 1 {
                            ", the same port on both"
                        } else {
                            ""
                        }
                    );
                };
                for l in &group {
                    used.entry(*l).or_default().insert(port);
                }
                placed.push((
                    i,
                    group
                        .iter()
                        .map(|l| Attachment {
                            leaf: *l,
                            leaf_port: port,
                        })
                        .collect(),
                ));
            }
        }
    }

    // Number per pod in leaf, then port order.
    placed.sort_by_key(|(_, links)| (links[0].leaf, links[0].leaf_port));
    let mut next: BTreeMap<u32, u32> = BTreeMap::new();
    Ok(placed
        .into_iter()
        .map(|(rule, links)| {
            let pod = links[0].leaf.group;
            let n = next.entry(pod).or_insert(FIRST_NUMBER);
            let id = NodeId::workload(pod, *n);
            *n += 1;
            Workload {
                id,
                kind: rules[rule].kind.clone(),
                links,
                routes: rules[rule].routes.clone(),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizing(pods: u32) -> Sizing {
        Sizing::from_pods(pods).unwrap()
    }

    fn names(w: &[Workload]) -> Vec<String> {
        w.iter()
            .map(|w| {
                let at: Vec<String> = w
                    .links
                    .iter()
                    .map(|a| format!("{}:{}", a.leaf.name(), a.leaf_port))
                    .collect();
                format!("{} {} {}", w.id.name(), w.kind, at.join("+"))
            })
            .collect()
    }

    #[test]
    fn parses_rules() {
        assert!(parse("").unwrap().is_empty());
        assert!(parse("# nothing yet\n").unwrap().is_empty());
        let r = parse(
            "- kind: linux\n  count: 2\n  leaves: pod1-2\n\
             - kind: sharpd\n  leaves: [le0101, le0216]\n\
             - kind: frr-host\n  attach: pair\n",
        )
        .unwrap();
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].count, 2);
        assert_eq!(r[1].count, 1);
        assert_eq!(r[2].leaves, Leaves::default());
        assert_eq!(r[2].attach, Attach::Pair);
        assert_eq!(r[2].routes, None);
        let r = parse("- kind: frr\n  routes: customers\n").unwrap();
        assert_eq!(r[0].routes.as_deref(), Some("customers"));
        let w = place(&r, &sizing(2)).unwrap();
        assert!(w.iter().all(|w| w.routes.as_deref() == Some("customers")));
        // JSON is YAML too.
        let j = parse(r#"[{"kind": "linux", "leaves": "pod2"}]"#).unwrap();
        assert_eq!(j[0].leaves, Leaves::One("pod2".into()));
        assert!(
            parse("- kind: linux\n  cuont: 2\n").is_err(),
            "typos are caught"
        );
        assert!(parse("- kind: linux\n  attach: triple\n").is_err());
    }

    #[test]
    fn picks() {
        assert_eq!("all".parse::<Pick>().unwrap(), Pick::All);
        assert_eq!("pod3".parse::<Pick>().unwrap(), Pick::Pods(3, 3));
        assert_eq!("pod2-4".parse::<Pick>().unwrap(), Pick::Pods(2, 4));
        assert_eq!("le0216".parse::<Pick>().unwrap(), Pick::Leaf(2, 16));
        for bad in ["pod0", "pod4-2", "le101", "sp0133", "pods", "le01x1"] {
            assert!(bad.parse::<Pick>().is_err(), "{bad}");
        }
    }

    #[test]
    fn numbered_by_leaf_and_port_not_rule_order() {
        let rules = parse(
            "- kind: b\n  leaves: le0102\n\
             - kind: a\n  count: 2\n  leaves: le0101\n\
             - kind: c\n  leaves: le0201\n",
        )
        .unwrap();
        let w = place(&rules, &sizing(2)).unwrap();
        assert_eq!(
            names(&w),
            [
                "wk01100 a le0101:17",
                "wk01101 a le0101:18",
                "wk01102 b le0102:17",
                "wk02100 c le0201:17",
            ]
        );
        // Adding a workload renumbers only those after it in its pod.
        let more = parse(
            "- kind: b\n  leaves: le0102\n\
             - kind: a\n  count: 3\n  leaves: le0101\n\
             - kind: c\n  leaves: le0201\n",
        )
        .unwrap();
        let w2 = place(&more, &sizing(2)).unwrap();
        assert_eq!(names(&w2)[..2], names(&w)[..2]);
        assert_eq!(names(&w2)[3], "wk01103 b le0102:17");
        assert_eq!(names(&w2)[4], "wk02100 c le0201:17");
    }

    #[test]
    fn ports_fill_in_rule_order() {
        let rules = parse("- kind: x\n  leaves: le0101\n- kind: y\n  leaves: pod1\n").unwrap();
        let w = place(&rules, &sizing(2)).unwrap();
        assert_eq!(w.len(), 17);
        assert_eq!(
            names(&w)[..2],
            ["wk01100 x le0101:17", "wk01101 y le0101:18"]
        );
        assert_eq!(names(&w)[2], "wk01102 y le0102:17");
    }

    #[test]
    fn pairs() {
        // le0103 picks the pair le0103 + le0104; a single on le0104 first
        // pushes the pair to the next port free on both.
        let rules = parse(
            "- kind: s\n  leaves: le0104\n\
             - kind: p\n  attach: pair\n  leaves: [le0103, le0104, le0201]\n",
        )
        .unwrap();
        let w = place(&rules, &sizing(2)).unwrap();
        assert_eq!(
            names(&w),
            [
                "wk01100 p le0103:18+le0104:18",
                "wk01101 s le0104:17",
                "wk02100 p le0201:17+le0202:17",
            ]
        );
    }

    #[test]
    fn limits() {
        let full = parse("- kind: x\n  count: 16\n").unwrap();
        let w = place(&full, &sizing(2)).unwrap();
        assert_eq!(w.len(), 2 * 16 * 16);
        assert_eq!(
            w.last().unwrap().id.name(),
            "wk02355",
            "at most 256 per pod"
        );
        let over = parse("- kind: x\n  count: 16\n- kind: y\n  leaves: le0205\n").unwrap();
        let e = format!("{:#}", place(&over, &sizing(2)).unwrap_err());
        assert!(
            e.contains("rule 2 (y)") && e.contains("no free workload port on le0205"),
            "{e}"
        );
        for (text, want) in [
            (
                "- kind: x\n  leaves: pod3\n",
                "pod 3 is not in this 2-pod lab",
            ),
            ("- kind: x\n  leaves: le0117\n", "leaf numbers are 1-16"),
            ("- kind: x\n  count: 0\n", "count must be at least 1"),
            ("- kind: 'a b'\n", "letters, digits"),
            (
                "- kind: x\n  leaves: [pod1, sp0133]\n",
                "not a leaf selection",
            ),
            ("- kind: x\n  routes: ../etc\n", "routes \"../etc\""),
        ] {
            let e = format!(
                "{:#}",
                place(&parse(text).unwrap(), &sizing(2)).unwrap_err()
            );
            assert!(e.contains(want), "{text}: {e}");
        }
    }

    #[test]
    fn workload_names_and_addresses() {
        let p = topocore::settings::Ipv6Prefix::DEFAULT;
        let w = NodeId::workload(1, 100);
        assert_eq!(w.name(), "wk01100");
        assert_eq!(w.loopback_v4().to_string(), "10.12.1.0");
        assert_eq!(w.loopback_v6(&p), "3fff:12:12:01:100::100");
        let w = NodeId::workload(3, 355);
        assert_eq!(w.loopback_v4().to_string(), "10.12.3.255");
        assert_eq!(w.loopback_v6(&p), "3fff:12:12:03:355::355");
        let other: topocore::settings::Ipv6Prefix = "3fff:100::/24".parse().unwrap();
        assert_eq!(w.loopback_v6(&other), "3fff:112:12:03:355::355");
    }
}
