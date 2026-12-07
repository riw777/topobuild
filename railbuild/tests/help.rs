//! The routing commands' help describes rail labs, not the butterfly.

use std::process::Command;

fn help(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_railbuild"))
        .args(args)
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn routing_help_is_about_rail_labs() {
    for cmd in ["apply", "clear", "plan"] {
        let h = help(&["routing", cmd]);
        assert!(h.contains("`groupN-M`"), "{cmd}:\n{h}");
        assert!(h.contains("groups' uplinks"), "{cmd}:\n{h}");
        for word in ["pod", "planes`", "plane routers", "spines"] {
            assert!(!h.contains(word), "{cmd} says {word:?}:\n{h}");
        }
    }
    assert!(help(&["routing", "apply"]).contains("for each group its rails"));
    assert!(help(&["routing", "clear"]).contains("one group at a time, fabric routers last"));
    assert!(help(&[]).contains("rail-only, rail-optimized and multi-plane"));
}
