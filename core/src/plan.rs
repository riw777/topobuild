//! The order `routing apply` works in: steps of routers, each with the
//! links routing should run on in that step.
//!
//! A session or adjacency only forms once both ends of a link have routing,
//! so the steps control when each part of the fabric comes up. The
//! topology decides the steps when the lab is built and writes them to
//! build/plan.json (see butterflybuild's `butterfly::plan` for the butterfly's); this
//! module reads them and does the rest the same way for any topology:
//!
//! - each step belongs to a *part* of the lab (`planes`, `pod 3`), which
//!   `--only` picks: `--only planes`, `--only pod3`, `--only pod2-5`;
//! - a step may have a *phase*; `--no-uplinks` leaves out the `uplinks`
//!   phase;
//! - each router in a step gets routing on all its links, or on links of
//!   some classes (the `class` of each interface in routers.json);
//! - clearing goes part by part in the reverse order, each part's routers
//!   at once (at most CHUNK in a step).
//!
//! After the last step every router has routing on every link: the same
//! configs as applying everything at once. `--only` and `--no-uplinks`
//! keep some of the steps; routers outside them keep what they have.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// File name of the plan, inside build/.
pub const PLAN_FILE: &str = "plan.json";

/// Version of the file's layout.
pub const FORMAT: u32 = 1;

/// Most routers in one step of plane routers, or of clearing.
pub const CHUNK: usize = 32;

/// The phase `--no-uplinks` leaves out.
pub const UPLINKS: &str = "uplinks";

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Batches {
    /// In steps, in the lab's bring-up order (see `routing plan`).
    Plan,
    /// Every router at once.
    All,
}

/// Which of a router's links have routing in a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "Value")]
pub enum Links {
    /// Written `"all"` in plan.json.
    All,
    /// Only links of these classes, e.g. `["inside"]`.
    Classes(Vec<String>),
}

impl Links {
    pub fn active(&self, interface: &Value) -> bool {
        match self {
            Links::All => true,
            Links::Classes(c) => c.iter().any(|c| interface["class"] == c.as_str()),
        }
    }

    /// The links of both: all if either has all, else every class of each.
    fn widen(&mut self, other: &Links) {
        match (&mut *self, other) {
            (Links::All, _) => {}
            (_, Links::All) => *self = Links::All,
            (Links::Classes(mine), Links::Classes(theirs)) => {
                for c in theirs {
                    if !mine.contains(c) {
                        mine.push(c.clone());
                    }
                }
            }
        }
    }
}

impl From<Links> for Value {
    fn from(l: Links) -> Value {
        match l {
            Links::All => Value::from("all"),
            Links::Classes(c) => Value::from(c),
        }
    }
}

impl TryFrom<Value> for Links {
    type Error = String;

    fn try_from(v: Value) -> Result<Links, String> {
        match v {
            Value::String(s) if s == "all" => Ok(Links::All),
            Value::Array(a) => a
                .into_iter()
                .map(|c| c.as_str().map(str::to_string))
                .collect::<Option<Vec<String>>>()
                .map(Links::Classes)
                .ok_or_else(|| "link classes must be strings".to_string()),
            other => Err(format!(
                "links must be \"all\" or a list of link classes, not {other}"
            )),
        }
    }
}

/// The part of the lab a step brings up: `planes`, `pod 3`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
}

impl Part {
    pub fn new(kind: &str, number: Option<u64>) -> Part {
        Part {
            kind: kind.to_string(),
            number,
        }
    }

    /// Steps merged into one (`--batches all`).
    fn together() -> Part {
        Part::new("", None)
    }
}

impl std::fmt::Display for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.number {
            Some(n) => write!(f, "{} {n}", self.kind),
            None => write!(f, "{}", self.kind),
        }
    }
}

/// plan.json: written by `build`, read by `routing apply`, `clear` and
/// `plan`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanFile {
    pub format: u32,
    /// Routers whose route counts show the whole fabric changing (asked
    /// after every step, before the step's own routers).
    pub watch: Vec<String>,
    pub steps: Vec<StepFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepFile {
    /// e.g. "planes 1 of 2", "pod 3 inside", "pod 3 uplinks".
    pub name: String,
    pub part: Part,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phase: String,
    pub routers: Vec<RouterLinks>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouterLinks {
    pub name: String,
    pub links: Links,
}

impl PlanFile {
    pub fn to_json(&self) -> Result<String> {
        let mut text = serde_json::to_string_pretty(self).context("writing plan.json")?;
        text.push('\n');
        Ok(text)
    }
}

/// A step, with routers as indexes in routers.json.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    pub part: Part,
    pub phase: String,
    /// (router index in routers.json, links with routing).
    pub routers: Vec<(usize, Links)>,
}

/// The lab's plan, read from plan.json against routers.json.
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub watch: Vec<usize>,
}

impl Plan {
    /// Read build/plan.json; `routers` as in build/routers.json.
    pub fn load(build_dir: &Path, routers: &[Value]) -> Result<Plan> {
        let file = build_dir.join(PLAN_FILE);
        let text = std::fs::read_to_string(&file).with_context(|| {
            format!(
                "reading {} (labs built before it existed: build again)",
                file.display()
            )
        })?;
        let plan: PlanFile =
            serde_json::from_str(&text).with_context(|| format!("reading {}", file.display()))?;
        Plan::new(plan, routers).with_context(|| format!("in {}", file.display()))
    }

    pub fn new(file: PlanFile, routers: &[Value]) -> Result<Plan> {
        if file.format != FORMAT {
            bail!(
                "format {} (this program reads {FORMAT}): build the lab again",
                file.format
            );
        }
        let index: BTreeMap<&str, usize> = routers
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r["name"].as_str().map(|n| (n, i)))
            .collect();
        let find = |name: &str| {
            index
                .get(name)
                .copied()
                .with_context(|| format!("router {name} is not in routers.json"))
        };
        let steps = file
            .steps
            .into_iter()
            .map(|s| {
                Ok(Step {
                    routers: s
                        .routers
                        .into_iter()
                        .map(|r| Ok((find(&r.name)?, r.links)))
                        .collect::<Result<_>>()?,
                    name: s.name,
                    part: s.part,
                    phase: s.phase,
                })
            })
            .collect::<Result<_>>()?;
        let watch = file.watch.iter().map(|n| find(n)).collect::<Result<_>>()?;
        Ok(Plan { steps, watch })
    }

    /// The parts, in the order of their first steps.
    fn parts(&self) -> Vec<&Part> {
        let mut parts: Vec<&Part> = Vec::new();
        for s in &self.steps {
            if !parts.contains(&&s.part) {
                parts.push(&s.part);
            }
        }
        parts
    }
}

/// A part of the lab picked with `--only`: a kind of part (`planes`,
/// `pod`: every pod), or numbered ones (`pod3`, `pod2-5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub kind: String,
    pub range: Option<(u64, u64)>,
}

impl std::str::FromStr for Pick {
    type Err = String;

    fn from_str(s: &str) -> Result<Pick, String> {
        let bad = || {
            format!(
                "{s:?}: expected a part (e.g. `fabric`), or numbered ones (`group2`, `group2-5`)"
            )
        };
        let split = s.find(|c: char| c.is_ascii_digit()).unwrap_or(s.len());
        let (kind, range) = s.split_at(split);
        if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_lowercase()) {
            return Err(bad());
        }
        if range.is_empty() {
            return Ok(Pick {
                kind: kind.to_string(),
                range: None,
            });
        }
        let (a, b) = range.split_once('-').unwrap_or((range, range));
        let (a, b): (u64, u64) = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
        if a == 0 || b < a {
            return Err(bad());
        }
        Ok(Pick {
            kind: kind.to_string(),
            range: Some((a, b)),
        })
    }
}

impl std::fmt::Display for Pick {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.range {
            None => write!(f, "{}", self.kind),
            Some((a, b)) if a == b => write!(f, "{}{a}", self.kind),
            Some((a, b)) => write!(f, "{}{a}-{b}", self.kind),
        }
    }
}

impl Pick {
    fn picks(&self, part: &Part) -> bool {
        self.kind == part.kind
            && match (self.range, part.number) {
                (None, _) => true,
                (Some((a, b)), Some(n)) => a <= n && n <= b,
                (Some(_), None) => false,
            }
    }
}

/// Which steps to run: `--only` and `--no-uplinks`.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Empty: everything.
    pub only: Vec<Pick>,
    pub no_uplinks: bool,
}

impl Selection {
    /// Every router gets routing on every link.
    pub fn is_everything(&self) -> bool {
        self.only.is_empty() && !self.no_uplinks
    }

    fn keeps(&self, step: &Step) -> bool {
        (self.only.is_empty() || self.only.iter().any(|p| p.picks(&step.part)))
            && !(self.no_uplinks && step.phase == UPLINKS)
    }

    /// Fails if `--only` names parts the lab doesn't have.
    fn check(&self, plan: &Plan) -> Result<()> {
        let parts = plan.parts();
        for pick in &self.only {
            let of_kind: Vec<u64> = parts
                .iter()
                .filter(|p| p.kind == pick.kind)
                .filter_map(|p| p.number)
                .collect();
            if !parts.iter().any(|p| p.kind == pick.kind) {
                let mut kinds: Vec<String> = Vec::new();
                for p in &parts {
                    let k = if p.number.is_some() {
                        format!("{}N", p.kind)
                    } else {
                        p.kind.clone()
                    };
                    if !kinds.contains(&k) {
                        kinds.push(k);
                    }
                }
                bail!(
                    "the lab has no part {:?}; its parts are {}",
                    pick.kind,
                    kinds.join(", ")
                );
            }
            if let Some((_, b)) = pick.range {
                let Some(&last) = of_kind.iter().max() else {
                    bail!("{} is not numbered: use --only {}", pick.kind, pick.kind);
                };
                if b > last {
                    bail!(
                        "the lab has {}s 1-{last}; there is no {} {b}",
                        pick.kind,
                        pick.kind
                    );
                }
            }
        }
        Ok(())
    }
}

/// The steps of `base` that `selection` keeps. Fails if it names parts the
/// lab doesn't have, or picks nothing.
pub fn plan(base: &Plan, batches: Batches, selection: &Selection) -> Result<Vec<Step>> {
    selection.check(base)?;
    let mut steps = base.steps.clone();
    steps.retain(|s| selection.keeps(s));
    if steps.is_empty() {
        bail!("--only and --no-uplinks leave nothing to apply");
    }
    if batches == Batches::All {
        let name = if selection.is_everything() {
            "all routers"
        } else {
            "all picked routers"
        };
        steps = vec![merge(name, &steps)];
    }
    Ok(steps)
}

/// The steps that take routing off the routers `include` says (back to
/// their base configs), the bring-up order reversed: part by part from the
/// last (for the butterfly: each pod leaving withdraws only its own
/// routes from the rest of the fabric, the plane routers last), each
/// part's routers at once, at most CHUNK to a step. Parts outside
/// `selection` are left alone; steps with no router to clear are dropped.
pub fn teardown(
    base: &Plan,
    batches: Batches,
    selection: &Selection,
    include: &dyn Fn(usize) -> bool,
) -> Result<Vec<Step>> {
    selection.check(base)?;
    let mut steps = Vec::new();
    for part in base.parts().into_iter().rev() {
        let routers: Vec<usize> = base
            .steps
            .iter()
            .filter(|s| &s.part == part)
            .flat_map(|s| s.routers.iter().map(|(i, _)| *i))
            .filter(|&i| include(i))
            .collect::<BTreeSet<usize>>()
            .into_iter()
            .collect();
        let chunks: Vec<&[usize]> = routers.chunks(CHUNK).collect();
        for (n, chunk) in chunks.iter().enumerate() {
            steps.push(Step {
                name: if chunks.len() == 1 {
                    format!("clear {part}")
                } else {
                    format!("clear {part} {} of {}", n + 1, chunks.len())
                },
                part: part.clone(),
                phase: String::new(),
                routers: chunk.iter().map(|&i| (i, Links::All)).collect(),
            });
        }
    }
    steps.retain(|s| selection.keeps(s));
    if batches == Batches::All && !steps.is_empty() {
        steps = vec![merge("clear all", &steps)];
    }
    Ok(steps)
}

/// Take the routers in `changed` out of `steps` and give them one step of
/// their own, first, with the links they would have at the end. For routers
/// whose current sets the new ones keep (a knob changed, or `--stack` adds
/// to them): stepping them would take routing off their links and put it
/// back. Steps left empty are dropped.
pub fn changes_first(steps: Vec<Step>, changed: &BTreeSet<usize>) -> Vec<Step> {
    if changed.is_empty() {
        return steps;
    }
    let theirs: Vec<Step> = steps
        .iter()
        .map(|s| Step {
            routers: s
                .routers
                .iter()
                .filter(|(i, _)| changed.contains(i))
                .cloned()
                .collect(),
            ..s.clone()
        })
        .collect();
    let mut out = vec![merge("routers already running these sets", &theirs)];
    out.extend(steps.into_iter().filter_map(|mut s| {
        s.routers.retain(|(i, _)| !changed.contains(i));
        (!s.routers.is_empty()).then_some(s)
    }));
    out.retain(|s| !s.routers.is_empty());
    out
}

/// One step doing everything `steps` do: each router with the most links
/// any of them gives it.
fn merge(name: &str, steps: &[Step]) -> Step {
    let mut links: BTreeMap<usize, Links> = BTreeMap::new();
    for (i, l) in steps.iter().flat_map(|s| &s.routers) {
        links
            .entry(*i)
            .and_modify(|e| e.widen(l))
            .or_insert_with(|| l.clone());
    }
    Step {
        name: name.to_string(),
        part: Part::together(),
        phase: String::new(),
        routers: links.into_iter().collect(),
    }
}

fn role(r: &Value) -> &str {
    r["role"].as_str().unwrap_or_default()
}

/// What a step does, for `routing plan`: e.g. "16 leaf (all links), 16
/// spine (inside links)".
pub fn describe(routers: &[Value], step: &Step) -> String {
    let mut groups: Vec<(&str, &Links, usize)> = Vec::new();
    for (i, l) in &step.routers {
        let r = role(&routers[*i]);
        match groups.iter_mut().find(|(gr, gl, _)| *gr == r && *gl == l) {
            Some(g) => g.2 += 1,
            None => groups.push((r, l, 1)),
        }
    }
    groups
        .iter()
        .map(|(r, l, n)| match l {
            Links::All => format!("{n} {r} (all links)"),
            Links::Classes(c) => format!("{n} {r} ({} links)", c.join(" and ")),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Routers (container names) to ask for route counts after `step`, at
/// most `max`: the plan's `watch` routers, which see the whole fabric
/// change, then routers spread evenly over the step.
pub fn sample(watch: &[usize], routers: &[Value], step: &Step, max: usize) -> Vec<String> {
    let mut picked: Vec<usize> = watch.to_vec();
    picked.dedup();
    picked.truncate(max);
    let rest: Vec<usize> = step
        .routers
        .iter()
        .map(|(i, _)| *i)
        .filter(|i| !picked.contains(i))
        .collect();
    let take = (max - picked.len()).min(rest.len());
    picked.extend((0..take).map(|k| rest[k * rest.len() / take]));
    picked
        .iter()
        .filter_map(|&i| routers[i]["container"].as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inside() -> Links {
        Links::Classes(vec!["inside".to_string()])
    }

    #[test]
    fn picks() {
        let pick = |kind: &str, range| Pick {
            kind: kind.to_string(),
            range,
        };
        assert_eq!("planes".parse::<Pick>(), Ok(pick("planes", None)));
        assert_eq!("pod".parse::<Pick>(), Ok(pick("pod", None)));
        assert_eq!("pod3".parse::<Pick>(), Ok(pick("pod", Some((3, 3)))));
        assert_eq!("pod2-5".parse::<Pick>(), Ok(pick("pod", Some((2, 5)))));
        for s in ["planes", "pod", "pod3", "pod2-5"] {
            assert_eq!(s.parse::<Pick>().unwrap().to_string(), s);
        }
        for bad in ["", "3", "pod0", "pod5-2", "pod1-", "Pod1", "pod-1", "pod1x"] {
            assert!(bad.parse::<Pick>().is_err(), "{bad}");
        }
    }

    #[test]
    fn links_in_the_file_and_widened() {
        assert_eq!(Value::from(Links::All), json!("all"));
        assert_eq!(Value::from(inside()), json!(["inside"]));
        assert_eq!(Links::try_from(json!("all")), Ok(Links::All));
        assert_eq!(Links::try_from(json!(["inside"])), Ok(inside()));
        assert!(Links::try_from(json!("some")).is_err());
        assert!(Links::try_from(json!([1])).is_err());
        let mut l = inside();
        l.widen(&Links::Classes(vec!["uplink".into(), "inside".into()]));
        assert_eq!(l, Links::Classes(vec!["inside".into(), "uplink".into()]));
        l.widen(&Links::All);
        assert_eq!(l, Links::All);
        let iface = json!({"name": "eth01", "class": "uplink"});
        assert!(!inside().active(&iface));
        assert!(Links::All.active(&iface));
    }

    #[test]
    fn unknown_router_or_format() {
        let rs = vec![json!({"name": "le0101", "role": "leaf"})];
        let file = |name: &str, format| PlanFile {
            format,
            watch: vec![],
            steps: vec![StepFile {
                name: "x".into(),
                part: Part::new("planes", None),
                phase: String::new(),
                routers: vec![RouterLinks {
                    name: name.into(),
                    links: Links::All,
                }],
            }],
        };
        assert!(Plan::new(file("le0101", FORMAT), &rs).is_ok());
        let e = Plan::new(file("le0999", FORMAT), &rs).unwrap_err();
        assert!(e.to_string().contains("le0999"), "{e}");
        assert!(Plan::new(file("le0101", 99), &rs).is_err());
    }
}
