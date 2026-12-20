//! What `routing apply` last put on each router: build/applied.json.
//!
//! Used to tell when an apply switches a router to a different set, so its
//! old routing is cleared first (see plan::teardown) -- or, with `--stack`,
//! to keep the router's current sets and add the new ones on top.
//! `build`, `deploy` and `destroy` remove the file: the routers start from
//! their base configs. A router missing from it is taken to have no routing.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::lab::Lab;

pub const FILE: &str = "applied.json";

/// The routing sets on a router, and the `--var` overrides they were
/// rendered with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The sets on the router, in the order they were applied.
    pub sets: Vec<String>,
    /// The --var overrides they were rendered with ("key=value").
    pub vars: Vec<String>,
    /// True when the router only received a subset of its links (e.g.
    /// `--no-uplinks` or an interrupted staged run): a later full apply
    /// must still step it rather than treating it as a tweak in place.
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
}

impl Entry {
    /// Whether applying `other` keeps all of this entry's sets, in the same
    /// order: it only adds routing, and takes none of this entry's off (a
    /// re-render of the same sets with new knobs also holds).
    pub fn stays_in(&self, other: &[String]) -> bool {
        let mut it = other.iter();
        self.sets
            .iter()
            .all(|s| it.any(|o| o == s))
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Default)]
pub struct Applied {
    path: PathBuf,
    routers: BTreeMap<String, Entry>,
}

fn path(lab: &Lab) -> PathBuf {
    lab.build_dir().join(FILE)
}

impl Applied {
    /// The lab's record (empty if there is none).
    pub fn load(lab: &Lab) -> Result<Applied> {
        let path = path(lab);
        let routers = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("reading {}", path.display()))?,
            Err(_) => BTreeMap::new(),
        };
        Ok(Applied { path, routers })
    }

    pub fn get(&self, router: &str) -> Option<&Entry> {
        self.routers.get(router)
    }

    /// Record what `router` has now (None: no routing).
    pub fn set(&mut self, router: &str, entry: Option<&Entry>) {
        match entry {
            Some(e) => self.routers.insert(router.to_string(), e.clone()),
            None => self.routers.remove(router),
        };
    }

    /// The one stack the routers in `names` all run, for `--stack` to add
    /// new sets on top of: their recorded sets and knobs, which must agree
    /// (routers with no routing yet are fine: they get the whole stack).
    /// `partial` is not part of the agreement: it only decides how a router
    /// is changed, not what it gets.
    pub fn uniform_stack(&self, names: &[&str]) -> Result<Option<Entry>> {
        let mut found: Option<(String, Entry)> = None;
        for n in names {
            let Some(e) = self.get(n) else {
                continue;
            };
            match &found {
                None => found = Some(((*n).to_string(), e.clone())),
                Some((_, f)) if f.sets == e.sets && f.vars == e.vars => {}
                Some((f, fe)) => bail!(
                    "the routers run different sets ({} runs {}; {} runs {}); \
                     apply to one part of the lab at a time (--only), or clear first",
                    f,
                    fe.sets.join(" + "),
                    n,
                    e.sets.join(" + ")
                ),
            }
        }
        Ok(found.map(|(_, e)| e))
    }

    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.routers)?;
        fs::write(&self.path, text + "\n")
            .with_context(|| format!("writing {}", self.path.display()))
    }
}

/// The stack after applying `new_sets` on top of what the routers run
/// (`recorded`): the recorded sets in their order, then the new ones not
/// already there.
pub fn stacked_sets(recorded: Option<&Entry>, new_sets: &[String]) -> Vec<String> {
    let mut sets = recorded.map(|e| e.sets.clone()).unwrap_or_default();
    for s in new_sets {
        if !sets.contains(s) {
            sets.push(s.clone());
        }
    }
    sets
}

/// The recorded `--var` strings with the new ones on top: each knob once,
/// the new value winning (in the new one's place in the list).
pub fn merged_vars(recorded: &[String], new_vars: &[String]) -> Vec<String> {
    let mut vars = recorded.to_vec();
    for v in new_vars {
        let key = v.split_once('=').map(|(k, _)| k.trim());
        vars.retain(|x| x.split_once('=').map(|(k, _)| k.trim()) != key);
        vars.push(v.clone());
    }
    vars
}

/// Forget what was applied: the routers are back to their base configs.
pub fn reset(lab: &Lab) -> Result<()> {
    let path = path(lab);
    if path.exists() {
        fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_reset() {
        let tmp = tempfile::tempdir().unwrap();
        let lab = Lab {
            root: tmp.path().to_path_buf(),
            name: "t".into(),
            settings: Default::default(),
        };
        fs::create_dir_all(lab.build_dir()).unwrap();
        let mut a = Applied::load(&lab).unwrap();
        assert!(a.get("le0101").is_none());
        let e = Entry {
            sets: vec!["isis".into()],
            vars: vec!["hello_multiplier=20".into()],
            partial: false,
        };
        let p = Entry {
            sets: vec!["isis".into()],
            vars: vec![],
            partial: true,
        };
        a.set("le0101", Some(&e));
        a.set("le0102", Some(&e));
        a.set("le0102", None);
        a.set("sp0133", Some(&p));
        a.save().unwrap();
        let b = Applied::load(&lab).unwrap();
        assert_eq!(b.get("le0101"), Some(&e));
        assert!(b.get("le0102").is_none());
        assert_eq!(b.get("sp0133"), Some(&p));
        // Older applied.json without `partial` still loads with partial = false.
        fs::write(
            lab.build_dir().join(FILE),
            r#"{"le0101":{"sets":["isis"],"vars":[]}}"#,
        )
        .unwrap();
        assert!(!Applied::load(&lab).unwrap().get("le0101").unwrap().partial);
        reset(&lab).unwrap();
        assert!(Applied::load(&lab).unwrap().get("le0101").is_none());
        reset(&lab).unwrap();
    }

    #[test]
    fn stays_in() {
        let entry = |sets: &[&str]| Entry {
            sets: sets.iter().map(|s| s.to_string()).collect(),
            vars: Vec::new(),
            partial: false,
        };
        // The same sets (a knob change), and a part of the new stack.
        assert!(entry(&["isis"]).stays_in(&["isis".into()]));
        assert!(entry(&["isis"]).stays_in(&["isis".into(), "ebgp".into()]));
        assert!(entry(&[]).stays_in(&[]));
        // A different set, or one out of order: taking routing off.
        assert!(!entry(&["ospf"]).stays_in(&["isis".into()]));
        assert!(!entry(&["ebgp", "isis"]).stays_in(&["isis".into(), "ebgp".into()]));
    }

    #[test]
    fn stacked_sets_and_merged_vars() {
        let e = Entry {
            sets: vec!["isis".into()],
            vars: vec!["hello_multiplier=20".into()],
            partial: false,
        };
        // A set already in the stack isn't repeated, and the new ones go
        // after the recorded ones.
        assert_eq!(
            stacked_sets(Some(&e), &["ebgp".into(), "isis".into()]),
            ["isis", "ebgp"]
        );
        assert_eq!(stacked_sets(None, &["isis".into(), "ebgp".into()]), ["isis", "ebgp"]);
        // A new value for a recorded knob wins, in the new one's place.
        assert_eq!(
            merged_vars(
                &["hello_multiplier=20".into()],
                &["metric=10".into(), "hello_multiplier=40".into()],
            ),
            ["metric=10", "hello_multiplier=40"]
        );
        assert_eq!(merged_vars(&[], &[]), Vec::<String>::new());
    }

    #[test]
    fn uniform_stack() {
        let tmp = tempfile::tempdir().unwrap();
        let lab = Lab {
            root: tmp.path().to_path_buf(),
            name: "t".into(),
            settings: Default::default(),
        };
        fs::create_dir_all(lab.build_dir()).unwrap();
        let mut a = Applied::load(&lab).unwrap();
        let e = Entry {
            sets: vec!["isis".into()],
            vars: Vec::new(),
            partial: false,
        };
        // No records: no stack to add to.
        assert_eq!(a.uniform_stack(&["le0101"]).unwrap(), None);
        a.set("le0101", Some(&e));
        a.set("sp0133", Some(&e));
        // Routers with no routing yet don't break the agreement.
        assert_eq!(
            a.uniform_stack(&["le0101", "le0201", "sp0133"]).unwrap(),
            Some(e.clone())
        );
        // A different stack (partial doesn't matter): an error that says
        // to pick a part or clear first.
        a.set("le0102", Some(&Entry { partial: true, ..e.clone() }));
        assert_eq!(
            a.uniform_stack(&["le0101", "le0102"]).unwrap(),
            Some(e.clone())
        );
        a.set("le0103", Some(&Entry { sets: vec!["ospf".into()], ..e.clone() }));
        let mixed = a.uniform_stack(&["le0101", "le0103"]).unwrap_err();
        assert!(mixed.to_string().contains("different sets"), "{mixed}");
    }
}
