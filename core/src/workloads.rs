//! Workloads: hosts attached to routers. The lab's workloads.yaml says
//! where (read by the topology tool, which places them); each workload's
//! kind is a folder in the lab's workloads/ with kind.yaml (read here) and
//! the files it binds. See docs/butterflybuild.md, "Workloads".

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use serde::Deserialize;

/// The rules file, in the lab folder. Optional: no file, no workloads.
pub const WORKLOADS_FILE: &str = "workloads.yaml";

/// Folder of workload kinds in the lab, and of rendered workload files in
/// build/ (build/workloads/<workload>/).
pub const WORKLOADS_DIR: &str = "workloads";

/// Folder of static route sets in the lab (routes/<name>.conf, or
/// routes/<name>.conf.j2 rendered for each workload).
pub const ROUTES_DIR: &str = "routes";

/// Description of a kind, inside its folder workloads/<kind>/.
pub const KIND_FILE: &str = "kind.yaml";

/// kind.yaml: how to run one kind of workload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kind {
    /// One line saying what the kind is.
    pub description: String,
    /// Container image. Default: the lab's image (lab.yaml).
    #[serde(default)]
    pub image: Option<String>,
    /// Command the container runs instead of the image's own (containerlab
    /// `cmd`), e.g. `sleep infinity` to keep FRR from starting.
    #[serde(default)]
    pub cmd: Option<String>,
    /// Files in the kind's folder -> where they go in the container. A file
    /// ending in .j2 is a template, rendered for each workload; others are
    /// copied as they are.
    #[serde(default)]
    pub binds: BTreeMap<String, String>,
    /// Commands run in the container once the lab is up (containerlab
    /// `exec`), in order.
    #[serde(default)]
    pub exec: Vec<String>,
    /// The workload runs BGP with its leaf. Routing sets see it as `bgp` on
    /// the leaf's `workload_ports` entry, and peer with it.
    #[serde(default)]
    pub bgp: bool,
    /// A folder in the container the workload writes output to (a
    /// collector's files, say), bound to logs/workloads/<workload>/ in the
    /// lab folder: writable, kept after destroy, set aside by deploy.
    #[serde(default)]
    pub logs: Option<String>,
}

impl Kind {
    /// Read kind.yaml text; bound files must be plain names in the folder.
    pub fn parse(text: &str) -> Result<Kind> {
        let kind: Kind = serde_norway::from_str(text)?;
        for (file, target) in &kind.binds {
            if file.is_empty() || file.contains('/') || file == KIND_FILE {
                bail!(
                    "binds: {file:?} must be a file in the kind's folder (no '/'), not {KIND_FILE}"
                );
            }
            if !target.starts_with('/') {
                bail!("binds: {file} goes to {target:?}, which must be an absolute path");
            }
        }
        if let Some(dir) = &kind.logs
            && !dir.starts_with('/')
        {
            bail!("logs: {dir:?} must be an absolute path in the container");
        }
        Ok(kind)
    }

    /// Name a bound file has once rendered: without .j2.
    pub fn output_name(file: &str) -> &str {
        file.strip_suffix(".j2").unwrap_or(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_files() {
        let k = Kind::parse(
            "description: plain host\ncmd: sleep infinity\n\
             binds:\n  setup.sh.j2: /etc/topobuild/setup.sh\n\
             exec:\n  - sh /etc/topobuild/setup.sh\n",
        )
        .unwrap();
        assert_eq!(k.image, None);
        assert_eq!(k.cmd.as_deref(), Some("sleep infinity"));
        assert_eq!(k.binds["setup.sh.j2"], "/etc/topobuild/setup.sh");
        assert_eq!(Kind::output_name("setup.sh.j2"), "setup.sh");
        assert_eq!(Kind::output_name("daemons"), "daemons");
        for (bad, want) in [
            ("description: x\nimgae: y\n", "unknown field"),
            ("description: x\nbinds:\n  ../a: /a\n", "no '/'"),
            ("description: x\nbinds:\n  a: etc/a\n", "absolute path"),
            ("image: x\n", "description"),
        ] {
            let e = format!("{:#}", Kind::parse(bad).unwrap_err());
            assert!(e.contains(want), "{bad}: {e}");
        }
    }
}
