//! routing apply's steps for the butterfly: butterflybuild's plan.json, read
//! and worked on by topocore's plan module.

use butterflybuild::butterfly;
use butterflybuild::sizing::Sizing;
use butterflybuild::topology::Topology;
use serde_json::Value;
use std::collections::BTreeSet;
use topocore::inventory::Inventory;
use topocore::plan::*;
use topocore::settings::Settings;

/// routers.json's routers, and plan.json read against them.
fn routers(pods: u32) -> (Vec<Value>, Plan) {
    let s = Settings {
        ..butterflybuild::butterfly::settings(pods)
    };
    let topo = Topology::with_prefix(Sizing::from_pods(pods).unwrap(), s.ipv6_prefix);
    let json = Inventory::new("t", &s, &butterfly::fabric(&topo), &Default::default())
        .to_json()
        .unwrap();
    let v: Value = serde_json::from_str(&json).unwrap();
    let rs = v["routers"].as_array().unwrap().clone();
    // Through the file, as `routing apply` reads it.
    let file: PlanFile = serde_json::from_str(&butterfly::plan(&topo).to_json().unwrap()).unwrap();
    let plan = Plan::new(file, &rs).unwrap();
    (rs, plan)
}

fn inside() -> Links {
    Links::Classes(vec!["inside".to_string()])
}

fn names(rs: &[Value], step: &Step) -> Vec<String> {
    step.routers
        .iter()
        .map(|(i, _)| rs[*i]["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn default_plan() {
    let (rs, base) = routers(2);
    let steps = plan(&base, Batches::Plan, &Selection::default()).unwrap();
    let step_names: Vec<&str> = steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        step_names,
        [
            "planes",
            "pod 1 inside",
            "pod 1 uplinks",
            "pod 2 inside",
            "pod 2 uplinks"
        ]
    );

    assert_eq!(steps[0].routers.len(), 16);
    assert!(names(&rs, &steps[0]).iter().all(|n| n.starts_with("fa")));

    let pod1 = &steps[1];
    assert_eq!(pod1.routers.len(), 32);
    for (i, links) in &pod1.routers {
        let n = rs[*i]["name"].as_str().unwrap();
        assert!(n.starts_with("le01") || n.starts_with("sp01"), "{n}");
        let want = if n.starts_with("le") {
            Links::All
        } else {
            inside()
        };
        assert_eq!(*links, want, "{n}");
    }
    let up = names(&rs, &steps[2]);
    assert_eq!(up.len(), 16);
    assert!(up.iter().all(|n| n.starts_with("sp01")));
    assert!(steps[2].routers.iter().all(|(_, l)| *l == Links::All));

    // Every router ends with all links: its last step has Links::All.
    let mut last = vec![None; rs.len()];
    for s in &steps {
        for (i, l) in &s.routers {
            last[*i] = Some(l.clone());
        }
    }
    assert!(last.iter().all(|l| *l == Some(Links::All)));
}

#[test]
fn spines_inside_have_only_leaf_links() {
    let (rs, base) = routers(2);
    let steps = plan(&base, Batches::Plan, &Selection::default()).unwrap();
    let (i, links) = steps[1]
        .routers
        .iter()
        .find(|(i, _)| rs[*i]["name"] == "sp0133")
        .unwrap();
    let ifaces = rs[*i]["interfaces"].as_array().unwrap();
    let active: Vec<&str> = ifaces
        .iter()
        .filter(|x| links.active(x))
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    assert_eq!(active.len(), 16);
    assert_eq!((active[0], active[15]), ("eth01", "eth16"));
}

#[test]
fn samples() {
    let (rs, base) = routers(2);
    let steps = plan(&base, Batches::Plan, &Selection::default()).unwrap();
    let s = sample(&base.watch, &rs, &steps[1], 16);
    assert_eq!(s.len(), 16);
    assert_eq!(
        &s[..4],
        [
            "clab-t-le0101",
            "clab-t-le0216",
            "clab-t-fa0101",
            "clab-t-fa0116"
        ]
    );
    // The rest come from the step, spread over it: leaves and spines.
    assert!(
        s[4..]
            .iter()
            .all(|c| c.starts_with("clab-t-le01") || c.starts_with("clab-t-sp01"))
    );
    assert!(s[4..].iter().any(|c| c.contains("sp01")));
    let mut d = s.clone();
    d.sort();
    d.dedup();
    assert_eq!(d.len(), s.len());
    assert_eq!(sample(&base.watch, &rs, &steps[0], 3).len(), 3);
}

fn select(only: &[&str], no_uplinks: bool) -> Selection {
    Selection {
        only: only.iter().map(|s| s.parse().unwrap()).collect(),
        no_uplinks,
    }
}

fn step_names(base: &Plan, batches: Batches, sel: &Selection) -> Vec<String> {
    plan(base, batches, sel)
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect()
}

#[test]
fn selections() {
    let (_, base) = routers(3);
    let s = |only: &[&str], no_up| step_names(&base, Batches::Plan, &select(only, no_up));
    assert_eq!(s(&["planes"], false), ["planes"]);
    assert_eq!(
        s(&["pod2-3"], false),
        [
            "pod 2 inside",
            "pod 2 uplinks",
            "pod 3 inside",
            "pod 3 uplinks"
        ]
    );
    assert_eq!(s(&["planes", "pod1"], true), ["planes", "pod 1 inside"]);
    assert_eq!(
        s(&[], true),
        ["planes", "pod 1 inside", "pod 2 inside", "pod 3 inside"]
    );
    // `pod`: every pod.
    assert_eq!(
        s(&["pod"], true),
        ["pod 1 inside", "pod 2 inside", "pod 3 inside"]
    );
    // Errors: a pod the lab doesn't have, a part it doesn't have, a
    // number on an unnumbered part.
    let e = plan(&base, Batches::Plan, &select(&["pod2-4"], false)).unwrap_err();
    assert_eq!(e.to_string(), "the lab has pods 1-3; there is no pod 4");
    let e = plan(&base, Batches::Plan, &select(&["spines"], false)).unwrap_err();
    assert_eq!(
        e.to_string(),
        "the lab has no part \"spines\"; its parts are planes, podN"
    );
    assert!(plan(&base, Batches::Plan, &select(&["planes2"], false)).is_err());
    assert!(plan(&base, Batches::Plan, &select(&["pod1"], false)).is_ok());
    assert!(
        plan(
            &base,
            Batches::Plan,
            &Selection {
                only: vec![],
                no_uplinks: false
            }
        )
        .is_ok()
    );
    assert!(select(&[], false).is_everything());
    assert!(!select(&[], true).is_everything());
}

#[test]
fn all_at_once_merges_the_picked_steps() {
    let (rs, base) = routers(2);
    let all = plan(&base, Batches::All, &select(&["pod2"], true)).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].name, "all picked routers");
    assert_eq!(all[0].routers.len(), 32);
    // Spines keep leaf links only; leaves all.
    for (i, l) in &all[0].routers {
        let want = if rs[*i]["role"] == "spine" {
            inside()
        } else {
            Links::All
        };
        assert_eq!(*l, want);
    }
    // Without --no-uplinks the spines' uplinks step wins: all links.
    let all = plan(&base, Batches::All, &select(&["pod2"], false)).unwrap();
    assert!(all[0].routers.iter().all(|(_, l)| *l == Links::All));
    assert_eq!(
        describe(
            &rs,
            &plan(&base, Batches::Plan, &Selection::default()).unwrap()[1]
        ),
        "16 leaf (all links), 16 spine (inside links)"
    );
}

#[test]
fn teardown_order() {
    let (rs, base) = routers(3);
    let names = |steps: Vec<Step>| -> Vec<String> { steps.into_iter().map(|s| s.name).collect() };
    let all = teardown(&base, Batches::Plan, &Selection::default(), &|_| true).unwrap();
    assert_eq!(all[0].routers.len(), 32);
    assert!(
        all.iter()
            .flat_map(|s| &s.routers)
            .all(|(_, l)| *l == Links::All)
    );
    assert_eq!(
        names(all),
        ["clear pod 3", "clear pod 2", "clear pod 1", "clear planes"]
    );
    // Only routers that need clearing; empty steps dropped.
    let only_pod2_leaves = |i: usize| rs[i]["pod"] == 2 && rs[i]["role"] == "leaf";
    let some = teardown(
        &base,
        Batches::Plan,
        &Selection::default(),
        &only_pod2_leaves,
    )
    .unwrap();
    assert_eq!(some.len(), 1);
    assert_eq!(some[0].routers.len(), 16);
    // Selection.
    assert_eq!(
        names(
            teardown(
                &base,
                Batches::Plan,
                &select(&["planes", "pod1"], false),
                &|_| true
            )
            .unwrap()
        ),
        ["clear pod 1", "clear planes"]
    );
    assert!(teardown(&base, Batches::Plan, &select(&["pod4"], false), &|_| true).is_err());
    let merged = teardown(&base, Batches::All, &Selection::default(), &|_| true).unwrap();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].routers.len(), rs.len());
}

#[test]
fn large_plan_and_all() {
    let (_, base) = routers(32);
    let steps = plan(&base, Batches::Plan, &Selection::default()).unwrap();
    // 256 plane routers in 8 steps, then 2 steps per pod.
    assert_eq!(steps.len(), 8 + 64);
    assert_eq!(steps[0].name, "planes 1 of 8");
    assert!(steps[..8].iter().all(|s| s.routers.len() == CHUNK));
    assert_eq!(steps[8].name, "pod 1 inside");
    assert_eq!(steps[71].name, "pod 32 uplinks");

    let all = plan(&base, Batches::All, &Selection::default()).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].routers.len(), 1280);
}

#[test]
fn changes_first_takes_routers_out_of_the_steps() {
    let (rs, base) = routers(2);
    let steps = plan(&base, Batches::Plan, &Selection::default()).unwrap();
    let idx = |n: &str| rs.iter().position(|r| r["name"] == n).unwrap();
    // A spine (in its pod's inside and uplinks steps), a leaf and a
    // plane router of pod 1, and every pod 2 router: pod 2's steps go.
    let mut changed: BTreeSet<usize> = ["sp0133", "le0101", "fa0101"].map(idx).into();
    changed.extend(
        rs.iter()
            .enumerate()
            .filter(|(_, r)| r["pod"] == 2)
            .map(|(i, _)| i),
    );
    let out = changes_first(steps.clone(), &changed);
    let names: Vec<&str> = out.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "routers already running these sets",
            "planes",
            "pod 1 inside",
            "pod 1 uplinks"
        ]
    );
    // Each changed router once, with the links it ends up with: all.
    assert_eq!(out[0].routers.len(), changed.len());
    assert!(out[0].routers.iter().all(|(_, l)| *l == Links::All));
    for s in &out[1..] {
        assert!(
            s.routers.iter().all(|(i, _)| !changed.contains(i)),
            "{}",
            s.name
        );
    }
    // The same routers as before, the changed ones in one step only.
    let before: BTreeSet<usize> = steps
        .iter()
        .flat_map(|s| s.routers.iter().map(|(i, _)| *i))
        .collect();
    let after: BTreeSet<usize> = out
        .iter()
        .flat_map(|s| s.routers.iter().map(|(i, _)| *i))
        .collect();
    assert_eq!(before, after);

    // Nothing changed: the steps as they were.
    assert_eq!(changes_first(steps.clone(), &BTreeSet::new()), steps);

    // With --no-uplinks a changed spine keeps only its leaf links.
    let sel = Selection {
        only: Vec::new(),
        no_uplinks: true,
    };
    let steps = plan(&base, Batches::Plan, &sel).unwrap();
    let out = changes_first(steps, &[idx("sp0133")].into());
    assert_eq!(out[0].routers, [(idx("sp0133"), inside())]);
}
