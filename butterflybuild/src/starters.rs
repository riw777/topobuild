//! The butterfly's starter labs, built into the program from
//! butterflybuild/starters/. `butterflybuild new` copies one into a new lab:
//! templates/, routing/, workloads/ and workloads.yaml.
//!
//! To add a starter: create starters/<name>/templates/ with every file in
//! TEMPLATE_FILES, and add a `starter!` line to STARTERS. To add a
//! routing set to a starter: create starters/<name>/routing/<set>/ with
//! every file in SET_FILES, and add the set's name to the line.
//! To add a workload kind: create starters/<name>/workloads/<kind>/ with
//! kind.yaml and the files it binds, and add the kind and its files to the
//! line.

use topocore::starters::{Starter, StarterKind, StarterSet};

/// A starter's templates/: one template per router role, and the files
/// every lab has.
pub const TEMPLATE_FILES: [&str; 5] = [
    "leaf.conf.j2",
    "spine.conf.j2",
    "plane.conf.j2",
    "daemons",
    "vtysh.conf",
];

/// A routing set's files: set.yaml and one template per router role.
pub const SET_FILES: [&str; 4] = ["set.yaml", "leaf.conf.j2", "spine.conf.j2", "plane.conf.j2"];

macro_rules! workload_kind {
    ($starter:literal, $kind:literal, [$($file:literal),* $(,)?]) => {
        StarterKind {
            name: $kind,
            files: &[
                (
                    "kind.yaml",
                    include_str!(concat!("../starters/", $starter, "/workloads/", $kind, "/kind.yaml")),
                ),
                $((
                    $file,
                    include_str!(concat!("../starters/", $starter, "/workloads/", $kind, "/", $file)),
                )),*
            ],
        }
    };
}

macro_rules! routing_set {
    ($starter:literal, $set:literal) => {
        StarterSet {
            name: $set,
            files: &[
                (
                    "set.yaml",
                    include_str!(concat!(
                        "../starters/",
                        $starter,
                        "/routing/",
                        $set,
                        "/set.yaml"
                    )),
                ),
                (
                    "leaf.conf.j2",
                    include_str!(concat!(
                        "../starters/",
                        $starter,
                        "/routing/",
                        $set,
                        "/leaf.conf.j2"
                    )),
                ),
                (
                    "spine.conf.j2",
                    include_str!(concat!(
                        "../starters/",
                        $starter,
                        "/routing/",
                        $set,
                        "/spine.conf.j2"
                    )),
                ),
                (
                    "plane.conf.j2",
                    include_str!(concat!(
                        "../starters/",
                        $starter,
                        "/routing/",
                        $set,
                        "/plane.conf.j2"
                    )),
                ),
            ],
        }
    };
}

macro_rules! starter {
    (
        $name:literal,
        [$($set:literal),* $(,)?],
        [$($kind:literal: [$($file:literal),* $(,)?]),* $(,)?]
    ) => {
        Starter {
            name: $name,
            routing: &[$(routing_set!($name, $set)),*],
            workloads: &[$(workload_kind!($name, $kind, [$($file),*])),*],
            workloads_file: Some(include_str!(concat!("../starters/", $name, "/workloads.yaml"))),
            files: &[
                (
                    "leaf.conf.j2",
                    include_str!(concat!("../starters/", $name, "/templates/leaf.conf.j2")),
                ),
                (
                    "spine.conf.j2",
                    include_str!(concat!("../starters/", $name, "/templates/spine.conf.j2")),
                ),
                (
                    "plane.conf.j2",
                    include_str!(concat!("../starters/", $name, "/templates/plane.conf.j2")),
                ),
                (
                    "daemons",
                    include_str!(concat!("../starters/", $name, "/templates/daemons")),
                ),
                (
                    "vtysh.conf",
                    include_str!(concat!("../starters/", $name, "/templates/vtysh.conf")),
                ),
            ],
        }
    };
}

pub const STARTERS: &[Starter] = &[starter!(
    "baseline",
    [
        "isis",
        "isis-tuned",
        "ebgp-0-unique-as",
        "ebgp-1-pod-spine-as",
        "ebgp-2-plane-as",
        "ebgp-3-leaf-filter",
        "ebgp-overlay-spines",
    ],
    [
        "linux": ["setup.sh.j2"],
        "frr": ["frr.conf.j2", "daemons", "vtysh.conf"],
        "exabgp": ["Dockerfile", "start.sh", "setup.sh.j2", "exabgp.conf.j2"],
        "bmp": ["Dockerfile", "pmbmpd.conf", "setup.sh.j2"],
    ]
)];

pub const DEFAULT_STARTER: &str = "baseline";

pub fn find(name: &str) -> Option<&'static Starter> {
    topocore::starters::find(STARTERS, name)
}

pub fn names() -> Vec<&'static str> {
    topocore::starters::names(STARTERS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn starters_have_required_files() {
        for s in STARTERS {
            let names: Vec<&str> = s.files.iter().map(|(n, _)| *n).collect();
            assert_eq!(names, TEMPLATE_FILES, "{}", s.name);
            for set in s.routing {
                let names: Vec<&str> = set.files.iter().map(|(n, _)| *n).collect();
                assert_eq!(names, SET_FILES, "{}/{}", s.name, set.name);
            }
        }
    }

    /// Every routing set folder in a starter is built in, and vice versa.
    #[test]
    fn every_routing_set_folder_is_built_in() {
        for s in STARTERS {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("starters")
                .join(s.name)
                .join("routing");
            let mut on_disk: Vec<String> = match std::fs::read_dir(dir) {
                Ok(d) => d
                    .map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect(),
                Err(_) => Vec::new(),
            };
            on_disk.sort();
            let mut built_in: Vec<String> = s.routing.iter().map(|r| r.name.to_string()).collect();
            built_in.sort();
            assert_eq!(on_disk, built_in, "{}", s.name);
        }
    }

    /// Every workload kind folder (and every file in it) is built in, and
    /// vice versa; each kind.yaml reads, and binds only its own files.
    #[test]
    fn every_workload_kind_is_built_in() {
        use topocore::workloads::{KIND_FILE, Kind};
        for s in STARTERS {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("starters")
                .join(s.name)
                .join("workloads");
            let mut on_disk: Vec<String> = match std::fs::read_dir(&dir) {
                Ok(d) => d
                    .flat_map(|e| {
                        let e = e.unwrap();
                        let kind = e.file_name().into_string().unwrap();
                        std::fs::read_dir(e.path()).unwrap().map(move |f| {
                            format!("{kind}/{}", f.unwrap().file_name().into_string().unwrap())
                        })
                    })
                    .collect(),
                Err(_) => Vec::new(),
            };
            on_disk.sort();
            let mut built_in: Vec<String> = s
                .workloads
                .iter()
                .flat_map(|k| k.files.iter().map(|(f, _)| format!("{}/{f}", k.name)))
                .collect();
            built_in.sort();
            assert_eq!(on_disk, built_in, "{}", s.name);
            for k in s.workloads {
                assert_eq!(k.files[0].0, KIND_FILE);
                let kind = Kind::parse(k.files[0].1).unwrap();
                // Every bound file is there; others (a Dockerfile) may be too.
                let files: Vec<&str> = k.files[1..].iter().map(|(f, _)| *f).collect();
                for f in kind.binds.keys() {
                    assert!(files.contains(&f.as_str()), "{}/{}: {f}", s.name, k.name);
                }
            }
        }
    }

    /// Every folder in starters/ is built in, and vice versa.
    #[test]
    fn every_starter_folder_is_built_in() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("starters");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        on_disk.sort();
        let mut built_in: Vec<String> = names().iter().map(|s| s.to_string()).collect();
        built_in.sort();
        assert_eq!(on_disk, built_in);
        assert!(find(DEFAULT_STARTER).is_some());
    }
}
