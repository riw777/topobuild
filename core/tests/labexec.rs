//! The labexec program, without Docker: finding the lab, picking nodes,
//! and refusing bad arguments. (Running commands is tried on a live lab;
//! see docs/labexec.md.)

use std::fs;
use std::process::Command;

const DATA: &str = r#"{
  "name": "t", "type": "clab",
  "nodes": {
    "le0101": {"shortname": "le0101", "longname": "clab-t-le0101", "group": "leaf",
               "kind": "linux", "image": "frr",
               "labels": {"role": "leaf", "pod": "1", "clab-node-name": "le0101"}},
    "sp0133": {"shortname": "sp0133", "longname": "clab-t-sp0133", "group": "spine",
               "kind": "linux", "image": "frr", "labels": {"role": "spine", "pod": "1"}},
    "fa0101": {"shortname": "fa0101", "longname": "clab-t-fa0101", "group": "plane",
               "kind": "linux", "image": "frr", "labels": {"role": "plane", "plane": "1"}}
  },
  "links": []
}"#;

fn labexec(dir: &std::path::Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_labexec"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn lists_picked_nodes() {
    let tmp = tempfile::tempdir().unwrap();
    // A topobuild lab folder: build/clab-<lab>/topology-data.json.
    let clab = tmp.path().join("t/build/clab-t");
    fs::create_dir_all(&clab).unwrap();
    fs::write(clab.join("topology-data.json"), DATA).unwrap();

    let (code, out, _) = labexec(tmp.path(), &["t", "label:pod=1", "--list"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "le0101\tclab-t-le0101\tleaf\tlinux\tpod=1,role=leaf\n\
         sp0133\tclab-t-sp0133\tspine\tlinux\tpod=1,role=spine\n"
    );
    let (_, out, _) = labexec(tmp.path(), &["t/build/clab-t", "all", "!group:spine", "-l"]);
    assert_eq!(out.lines().count(), 2);
    let (_, out, _) = labexec(
        tmp.path(),
        &["t/build/clab-t/topology-data.json", "fa*", "-l"],
    );
    assert!(out.starts_with("fa0101\t"));
}

#[test]
fn refuses_bad_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("topology-data.json"), DATA).unwrap();
    let dir = tmp.path();
    for (args, says) in [
        (vec![".", "le0101"], "no command"),
        (
            vec![".", "le0101", "-c", "show version", "--", "true"],
            "not both",
        ),
        (vec![".", "le9999", "-c", "x"], "no node of lab t matches"),
        (vec![".", "pod:1", "-c", "x"], "unknown term"),
        (vec!["nowhere", "all", "-c", "x"], "no such file"),
        (vec![".", "all", "--name", "../bad", "-c", "x"], "--name"),
    ] {
        let (code, _, err) = labexec(dir, &args);
        assert_eq!(code, 2, "{args:?}");
        assert!(err.contains(says), "{args:?}: {err}");
    }
    // Nothing was run, so nothing was written.
    assert!(!dir.join("labexec").exists());
}
