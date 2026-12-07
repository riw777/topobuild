//! The routing commands' help describes the butterfly's parts and order.

use std::process::Command;

fn help(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_butterflybuild"))
        .args(args)
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn routing_help_is_about_the_butterfly() {
    for cmd in ["apply", "clear", "plan"] {
        let h = help(&["routing", cmd]);
        assert!(
            h.contains("`podN-M`") && h.contains("pods' uplinks"),
            "{cmd}:\n{h}"
        );
        assert!(!h.contains("group"), "{cmd}:\n{h}");
    }
    assert!(help(&["routing", "apply"]).contains("for each pod its inside"));
    assert!(help(&["routing", "clear"]).contains("one pod at a time, plane routers last"));
    assert!(help(&["build"]).contains("--pods"));
}
