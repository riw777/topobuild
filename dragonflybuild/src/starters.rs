//! dragonflybuild's starter labs, built into the program from
//! dragonflybuild/starters/. `dragonflybuild new` copies one into a new
//! lab.
//!
//! To add a file, a routing set or a starter, add it here as well as in
//! the folder (the tests check that the two match).

use topocore::starters::{Starter, StarterSet};

/// A starter's templates/: the one router role's template, and the files
/// every lab has.
pub const TEMPLATE_FILES: [&str; 3] = ["router.conf.j2", "daemons", "vtysh.conf"];

/// A routing set's files.
pub const SET_FILES: [&str; 2] = ["set.yaml", "router.conf.j2"];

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
        file!("baseline/templates", "router.conf.j2"),
        file!("baseline/templates", "daemons"),
        file!("baseline/templates", "vtysh.conf"),
    ],
    routing: &[
        StarterSet {
            name: "ebgp-minimal",
            files: &[
                file!("baseline/routing/ebgp-minimal", "set.yaml"),
                file!("baseline/routing/ebgp-minimal", "router.conf.j2"),
            ],
        },
        StarterSet {
            name: "isis",
            files: &[
                file!("baseline/routing/isis", "set.yaml"),
                file!("baseline/routing/isis", "router.conf.j2"),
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
                for (n, text) in set.files {
                    assert_eq!(
                        std::fs::read_to_string(dir.join("routing").join(set.name).join(n))
                            .unwrap(),
                        *text
                    );
                }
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
