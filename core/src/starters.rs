//! Starter labs: what a topology tool copies into a new lab with `new`
//! (templates/, routing/, workloads/ and workloads.yaml). The tool builds
//! its starters into the program (butterfly: butterflybuild/src/starters.rs).

pub struct Starter {
    pub name: &'static str,
    /// templates/: (file name, contents).
    pub files: &'static [(&'static str, &'static str)],
    /// Routing sets copied into the lab's routing/.
    pub routing: &'static [StarterSet],
    /// Workload kinds copied into the lab's workloads/.
    pub workloads: &'static [StarterKind],
    /// workloads.yaml, if the starter has one.
    pub workloads_file: Option<&'static str>,
}

pub struct StarterKind {
    pub name: &'static str,
    /// (file name, contents): kind.yaml first.
    pub files: &'static [(&'static str, &'static str)],
}

pub struct StarterSet {
    pub name: &'static str,
    /// (file name, contents): set.yaml and the templates.
    pub files: &'static [(&'static str, &'static str)],
}

/// The starter called `name`.
pub fn find(starters: &'static [Starter], name: &str) -> Option<&'static Starter> {
    starters.iter().find(|s| s.name == name)
}

pub fn names(starters: &'static [Starter]) -> Vec<&'static str> {
    starters.iter().map(|s| s.name).collect()
}
