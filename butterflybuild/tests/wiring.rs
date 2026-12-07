//! Checks the data model against the original hand-written templates in
//! tests/fixtures/ (a 4-plane build, pods 5-8). See tests/fixtures/README.md
//! for the placeholders.

mod common;

use common::{LinkSet, fixture, fixture_pod_links, pair};

use butterflybuild::sizing::Sizing;
use butterflybuild::topology::{NodeId, Role, Topology, port_name};

const PODS: u32 = 8; // 4 planes, s = 4, as in the fixtures

fn topo() -> Topology {
    Topology::build(Sizing::from_pods(PODS).unwrap())
}

/// Model links touching any leaf or spine of `pod`.
fn model_pod_links(t: &Topology, pod: u32) -> LinkSet {
    t.links
        .iter()
        .filter(|l| {
            [&l.a, &l.b]
                .iter()
                .any(|e| e.node.role != Role::Plane && e.node.group == pod)
        })
        .map(|l| {
            pair(
                format!("{}:{}", l.a.node.name(), port_name(l.a.port)),
                format!("{}:{}", l.b.node.name(), port_name(l.b.port)),
            )
        })
        .collect()
}

#[test]
fn pod_yaml_wiring_matches_model() {
    let yaml = fixture("pod-template.yaml");
    let t = topo();
    for pod in 1..=PODS {
        let want = fixture_pod_links(&yaml, pod);
        assert_eq!(want.len(), 512, "pod {pod}");
        assert_eq!(model_pod_links(&t, pod), want, "pod {pod}");
    }
}

/// (port, peer name, ipv6 address) for each interface in a filled-in
/// router fixture, plus the loopback addresses.
#[derive(Debug, PartialEq, Eq)]
struct RouterConf {
    hostname: String,
    interfaces: Vec<(u32, String, String)>,
    lo_v4: String,
    lo_v6: String,
}

fn parse_conf(text: &str) -> RouterConf {
    let mut hostname = String::new();
    let mut interfaces = Vec::new();
    let (mut lo_v4, mut lo_v6) = (String::new(), String::new());
    let mut port: Option<u32> = None;
    let mut in_lo = false;
    let mut peer = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(h) = line.strip_prefix("hostname ") {
            hostname = h.to_string();
        } else if let Some(name) = line.strip_prefix("interface eth") {
            port = Some(name.parse().unwrap());
        } else if line == "int lo" {
            in_lo = true;
        } else if let Some(p) = line.strip_prefix("description to ") {
            peer = p.to_string();
        } else if let Some(a) = line.strip_prefix("ipv6 address ") {
            let a = a.split('/').next().unwrap().to_string();
            match port {
                Some(p) => interfaces.push((p, peer.clone(), a)),
                None if in_lo => lo_v6 = a,
                None => panic!("address outside interface: {line}"),
            }
        } else if let Some(a) = line.strip_prefix("ip address ") {
            lo_v4 = a.split('/').next().unwrap().to_string();
        } else if line == "exit" {
            port = None;
            in_lo = false;
        }
    }
    RouterConf {
        hostname,
        interfaces,
        lo_v4,
        lo_v6,
    }
}

/// The same facts, from the model. `max_port` limits which interfaces are
/// compared (the plane fixture only covers eth01-16).
fn model_conf(t: &Topology, id: NodeId, max_port: u32) -> RouterConf {
    let node = t.node(id).unwrap();
    RouterConf {
        hostname: id.name(),
        interfaces: node
            .interfaces
            .iter()
            .filter(|i| i.port <= max_port)
            .map(|i| (i.port, i.peer.name(), i.ipv6.clone()))
            .collect(),
        lo_v4: id.loopback_v4().to_string(),
        lo_v6: id.loopback_v6(&t.prefix),
    }
}

#[test]
fn leaf_fixture_matches_model() {
    let t = topo();
    for pod in 1..=PODS {
        for n in 1..=16 {
            let text = common::leaf(pod, n);
            assert_eq!(parse_conf(&text), model_conf(&t, NodeId::leaf(pod, n), 32));
        }
    }
}

#[test]
fn spine_fixture_matches_model() {
    let t = topo();
    for pod in 1..=PODS {
        for n in 33..=48 {
            let text = common::spine(pod, n);
            assert_eq!(parse_conf(&text), model_conf(&t, NodeId::spine(pod, n), 32));
        }
    }
}

#[test]
fn plane_fixture_matches_model() {
    let t = topo();
    for plane in 1..=4 {
        for r in 1..=16 {
            let text = common::plane(plane, r);
            // fixture covers pods 1-4 only: eth01-16
            assert_eq!(
                parse_conf(&text),
                model_conf(&t, NodeId::plane(plane, r), 16)
            );
        }
    }
}
