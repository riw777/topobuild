//! What `routing apply` last put on each router: build/applied.json.
//!
//! Used to tell when an apply switches a router to a different set, so its
//! old routing is cleared first (see plan::teardown). `build`, `deploy`
//! and `destroy` remove the file: the routers start from their base
//! configs. A router missing from it is taken to have no routing.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::lab::Lab;

pub const FILE: &str = "applied.json";

/// The routing sets on a router, and the `--var` overrides they were
/// rendered with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub sets: Vec<String>,
    pub vars: Vec<String>,
    /// True when the router only received a subset of its links (e.g.
    /// `--no-uplinks` or an interrupted staged run): a later full apply
    /// must still step it rather than treating it as a tweak in place.
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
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

    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.routers)?;
        fs::write(&self.path, text + "\n")
            .with_context(|| format!("writing {}", self.path.display()))
    }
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
}
