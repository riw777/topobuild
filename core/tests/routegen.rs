//! The routegen program.

use std::process::Command;

fn routegen(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_routegen"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn writes_routes() {
    let (ok, out, _) = routegen(&["10.100.0.0/24", "--count", "2", "--tag", "5"]);
    assert!(ok);
    assert_eq!(
        out,
        "! routegen 10.100.0.0/24 --count 2 --tag 5\n\
         ip route 10.100.0.0/24 blackhole tag 5\n\
         ip route 10.100.1.0/24 blackhole tag 5\n"
    );
    let (ok, out, _) = routegen(&["3fff:f00::/48", "-n", "reject", "--no-header"]);
    assert!(ok);
    assert_eq!(out, "ipv6 route 3fff:f00::/48 reject\n");
}

#[test]
fn refuses_bad_input() {
    for args in [
        &["10.100.0.1/24"][..],
        &["255.255.255.0/24", "-c", "2"],
        &["3fff::/32", "-n", "192.0.2.1"],
    ] {
        let (ok, out, err) = routegen(args);
        assert!(!ok && out.is_empty() && !err.is_empty(), "{args:?}: {err}");
    }
}
