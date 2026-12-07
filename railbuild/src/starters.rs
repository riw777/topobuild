//! railbuild's starter labs, built into the program from
//! railbuild/starters/. `railbuild new` copies one into a new lab.
//!
//! To add a file, a routing set or a starter, add it here as well as in
//! the folder (the tests check that the two match).

use topocore::starters::{Starter, StarterSet};

/// A starter's templates/: one template per router role, and the files
/// every lab has.
pub const TEMPLATE_FILES: [&str; 5] = [
    "leaf.conf.j2",
    "spine.conf.j2",
    "fabric.conf.j2",
    "daemons",
    "vtysh.conf",
];

/// A routing set's files.
pub const SET_FILES: [&str; 4] = [
    "set.yaml",
    "leaf.conf.j2",
    "spine.conf.j2",
    "fabric.conf.j2",
];

macro_rules! file {
    ($path:literal, $name:literal) => {
        (
            $name,
            include_str!(concat!("../starters/", $path, "/", $name)),
        )
    };
}

pub const STARTERS: &[Starter] = &[Starter {
    name: "baseline",
    files: &[
        file!("baseline/templates", "leaf.conf.j2"),
        file!("baseline/templates", "spine.conf.j2"),
        file!("baseline/templates", "fabric.conf.j2"),
        file!("baseline/templates", "daemons"),
        file!("baseline/templates", "vtysh.conf"),
    ],
    routing: &[
        StarterSet {
            name: "ebgp-0-unique-as",
            files: &[
                file!("baseline/routing/ebgp-0-unique-as", "set.yaml"),
                file!("baseline/routing/ebgp-0-unique-as", "leaf.conf.j2"),
                file!("baseline/routing/ebgp-0-unique-as", "spine.conf.j2"),
                file!("baseline/routing/ebgp-0-unique-as", "fabric.conf.j2"),
            ],
        },
        StarterSet {
            name: "ebgp-1-fabric-as",
            files: &[
                file!("baseline/routing/ebgp-1-fabric-as", "set.yaml"),
                file!("baseline/routing/ebgp-1-fabric-as", "leaf.conf.j2"),
                file!("baseline/routing/ebgp-1-fabric-as", "spine.conf.j2"),
                file!("baseline/routing/ebgp-1-fabric-as", "fabric.conf.j2"),
            ],
        },
        StarterSet {
            name: "ebgp-2-nic-filter",
            files: &[
                file!("baseline/routing/ebgp-2-nic-filter", "set.yaml"),
                file!("baseline/routing/ebgp-2-nic-filter", "leaf.conf.j2"),
                file!("baseline/routing/ebgp-2-nic-filter", "spine.conf.j2"),
                file!("baseline/routing/ebgp-2-nic-filter", "fabric.conf.j2"),
            ],
        },
        StarterSet {
            name: "ebgp-x-group-as",
            files: &[
                file!("baseline/routing/ebgp-x-group-as", "set.yaml"),
                file!("baseline/routing/ebgp-x-group-as", "leaf.conf.j2"),
                file!("baseline/routing/ebgp-x-group-as", "spine.conf.j2"),
                file!("baseline/routing/ebgp-x-group-as", "fabric.conf.j2"),
            ],
        },
        StarterSet {
            name: "isis",
            files: &[
                file!("baseline/routing/isis", "set.yaml"),
                file!("baseline/routing/isis", "leaf.conf.j2"),
                file!("baseline/routing/isis", "spine.conf.j2"),
                file!("baseline/routing/isis", "fabric.conf.j2"),
            ],
        },
    ],
    workloads: &[],
    workloads_file: None,
}];

pub const DEFAULT_STARTER: &str = "baseline";

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Every file in starters/ is built in, and vice versa.
    #[test]
    fn built_in_matches_the_folder() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("starters");
        for s in STARTERS {
            let dir = root.join(s.name);
            let names: Vec<&str> = s.files.iter().map(|(n, _)| *n).collect();
            assert_eq!(names, TEMPLATE_FILES);
            for (n, text) in s.files {
                assert_eq!(
                    std::fs::read_to_string(dir.join("templates").join(n)).unwrap(),
                    *text
                );
            }
            let mut on_disk: Vec<String> = std::fs::read_dir(dir.join("routing"))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            on_disk.sort();
            let built: Vec<&str> = s.routing.iter().map(|r| r.name).collect();
            assert_eq!(on_disk, built);
            for set in s.routing {
                let names: Vec<&str> = set.files.iter().map(|(n, _)| *n).collect();
                assert_eq!(names, SET_FILES, "{}", set.name);
            }
        }
        let mut on_disk: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        on_disk.sort();
        assert_eq!(on_disk, ["baseline"]);
    }
}
