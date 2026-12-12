//! The butterfly's bring-up order, written to build/plan.json at build:
//!
//! 1. plane routers (in groups of at most plan::CHUNK): nothing forms
//!    yet, no spine has routing toward them;
//! 2. for each pod, inside: its leaves, and its spines' `inside` links
//!    (to the leaves); the pod converges on its own;
//! 3. then that pod's uplinks: its spines' links to the planes; the pod
//!    joins the fabric.
//!
//! Parts: `planes`, and `pod N`; the uplinks steps have phase `uplinks`.
//!
//! Also: the butterfly as the core sees it (`fabric`): every node's
//! template variables and labels, and the links by name. The butterfly's
//! own layout (names, numbers, addresses, which links) is in topology.rs,
//! sizing.rs and workloads.rs.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::sizing::{MAX_PODS, MIN_PODS, Sizing};
use crate::topology::{Interface, NodeId, Role, Topology};
use topocore::fabric::{self, Vars};
use topocore::lab::Lab;
use topocore::plan::{self, CHUNK, Links, Part, PlanFile, RouterLinks, StepFile};
use topocore::settings::{Ipv6Prefix, SETTINGS_FILE, Settings};

/// The butterfly's own settings in lab.yaml.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ButterflySettings {
    /// Number of pods; planes follow from it.
    pub pods: u32,
}

/// First lines of a new lab's lab.yaml.
pub const SETTINGS_HEADER: &str = "\
# Settings for this lab, read by `butterflybuild build`.
# `butterflybuild build --pods N` or `--image ...` override them for one build.
";

/// lab.yaml's block for the butterfly's own settings.
pub fn settings_block(own: &ButterflySettings) -> String {
    format!(
        "\n# Number of pods ({MIN_PODS}-{MAX_PODS}). Planes are calculated from this.\npods: {}\n",
        own.pods
    )
}

/// A butterfly lab's settings: the defaults, with `pods`.
pub fn settings(pods: u32) -> Settings {
    let mut s = Settings {
        topology: "butterfly".to_string(),
        ..Default::default()
    };
    s.tool.insert("pods".into(), pods.into());
    s
}

/// lab.yaml for a new lab, as `butterflybuild new` writes it.
pub fn new_settings() -> String {
    settings(MIN_PODS).to_yaml(
        SETTINGS_HEADER,
        &settings_block(&ButterflySettings { pods: MIN_PODS }),
    )
}

/// The number of pods in `settings` (lab.yaml), checked.
pub fn pods(settings: &Settings) -> Result<u32> {
    let own: ButterflySettings = settings.tool_settings()?;
    Sizing::from_pods(own.pods).with_context(|| format!("in {SETTINGS_FILE}: pods"))?;
    Ok(own.pods)
}

/// The lab's topology from its settings (pods, or `pods_override`;
/// ipv6_prefix) and its workloads.yaml.
pub fn build(
    lab: &Lab,
    settings: &Settings,
    pods_override: Option<u32>,
) -> Result<fabric::Topology> {
    let pods = match pods_override {
        Some(p) => p,
        None => pods(settings)?,
    };
    let sizing = Sizing::from_pods(pods)?;
    let placed = crate::placement::place_workloads(lab, &sizing)?;
    Ok(fabric(
        &Topology::with_prefix(sizing, settings.ipv6_prefix).with_workloads(placed),
    ))
}

/// `topo` as the core sees it.
pub fn fabric(topo: &Topology) -> fabric::Topology {
    let interfaces = |list: &[Interface]| -> Vec<fabric::Interface> {
        list.iter()
            .map(|i| fabric::Interface {
                port: i.port,
                ipv6: i.ipv6.clone(),
                prefix_len: i.prefix_len,
                peer: i.peer.name(),
                peer_port: i.peer_port,
                peer_ipv6: i.peer_ipv6.clone(),
                class: i.class.to_string(),
            })
            .collect()
    };
    let mut lab_vars = Vars::new();
    lab_vars.insert("pods".into(), topo.sizing.pods.into());
    lab_vars.insert("planes".into(), topo.sizing.planes.into());
    lab_vars.insert(
        "spines_per_plane".into(),
        topo.sizing.spines_per_plane().into(),
    );
    fabric::Topology {
        kind: "butterfly".to_string(),
        summary: format!("{} pods, {} planes", topo.sizing.pods, topo.sizing.planes),
        prefix: topo.prefix,
        lab_vars,
        routers: topo
            .nodes
            .iter()
            .map(|n| fabric::Router {
                name: n.id.name(),
                role: role_name(n.id.role).to_string(),
                labels: labels(&n.id),
                checked: n.id.role == Role::Leaf,
                vars: vars(n.id, &topo.prefix),
                interfaces: interfaces(&n.interfaces),
            })
            .collect(),
        links: topo
            .links
            .iter()
            .map(|l| fabric::Link {
                a: fabric::End {
                    node: l.a.node.name(),
                    port: l.a.port,
                },
                b: fabric::End {
                    node: l.b.node.name(),
                    port: l.b.port,
                },
            })
            .collect(),
        workloads: topo
            .workloads
            .iter()
            .map(|w| fabric::Workload {
                name: w.id.name(),
                kind: w.kind.clone(),
                routes: w.routes.clone(),
                labels: labels(&w.id),
                vars: vars(w.id, &topo.prefix),
                interfaces: interfaces(&w.interfaces),
            })
            .collect(),
        plan: plan(topo),
        warnings: Vec::new(),
    }
}

/// Labels a node gets in the topology and routers.json: role, and pod
/// (leaf, spine, workload) or plane (plane router).
pub fn labels(id: &NodeId) -> Vec<(String, String)> {
    let place = if id.role == Role::Plane {
        "plane"
    } else {
        "pod"
    };
    vec![
        ("role".to_string(), role_name(id.role).to_string()),
        (place.to_string(), id.group.to_string()),
    ]
}

pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::Leaf => "leaf",
        Role::Spine => "spine",
        Role::Plane => "plane",
        Role::Workload => "workload",
    }
}

/// Identity of a node: what its templates see of it beyond its links, and
/// what its peers' interfaces see as `peer`.
#[derive(Debug, Serialize)]
pub struct RouterVars {
    pub name: String,
    pub role: &'static str,
    pub device_id: String,
    /// Pod number (leaf, spine, workload) or plane number (plane).
    pub group: u32,
    /// Pod number; absent on plane routers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pod: Option<u32>,
    /// Plane number; absent on leaf and spine routers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<u32>,
    /// Router number: leaf 1-16, spine 33-48, plane 1-16 (workload 100-).
    pub number: u32,
    pub loopback_v4: String,
    pub loopback_v6: String,
    /// Leaf only: its workload block, with prefix length (3fff:3:0101::/48).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workload_prefix: Option<String>,
}

impl RouterVars {
    pub fn new(id: NodeId, prefix: &Ipv6Prefix) -> Self {
        let is_plane = id.role == Role::Plane;
        RouterVars {
            name: id.name(),
            role: role_name(id.role),
            device_id: id.device_id(),
            group: id.group,
            pod: (!is_plane).then_some(id.group),
            plane: is_plane.then_some(id.group),
            number: id.number,
            loopback_v4: id.loopback_v4().to_string(),
            loopback_v6: id.loopback_v6(prefix),
            workload_prefix: id.workload_prefix(prefix),
        }
    }
}

/// A node's RouterVars as template variables.
pub fn vars(id: NodeId, prefix: &Ipv6Prefix) -> Vars {
    match serde_json::to_value(RouterVars::new(id, prefix)) {
        Ok(serde_json::Value::Object(m)) => m,
        _ => unreachable!("RouterVars serializes to a map"),
    }
}

fn routers(names: &[String], links: &Links) -> Vec<RouterLinks> {
    names
        .iter()
        .map(|n| RouterLinks {
            name: n.clone(),
            links: links.clone(),
        })
        .collect()
}

/// The steps for `topo`.
pub fn plan(topo: &Topology) -> PlanFile {
    let of = |role: Role, pod: Option<u32>| -> Vec<String> {
        topo.nodes
            .iter()
            .filter(|n| n.id.role == role && pod.is_none_or(|p| n.id.group == p))
            .map(|n| n.id.name())
            .collect()
    };
    let mut steps = Vec::new();
    let planes = of(Role::Plane, None);
    let chunks: Vec<&[String]> = planes.chunks(CHUNK).collect();
    for (n, chunk) in chunks.iter().enumerate() {
        steps.push(StepFile {
            name: if chunks.len() == 1 {
                "planes".to_string()
            } else {
                format!("planes {} of {}", n + 1, chunks.len())
            },
            part: Part::new("planes", None),
            phase: String::new(),
            routers: routers(chunk, &Links::All),
        });
    }
    for p in 1..=topo.sizing.pods {
        let (leaves, spines) = (of(Role::Leaf, Some(p)), of(Role::Spine, Some(p)));
        let mut inside = routers(&leaves, &Links::All);
        inside.extend(routers(
            &spines,
            &Links::Classes(vec![
                crate::topology::link_class(Role::Leaf, Role::Spine).into(),
            ]),
        ));
        steps.push(StepFile {
            name: format!("pod {p} inside"),
            part: Part::new("pod", Some(p.into())),
            phase: "inside".to_string(),
            routers: inside,
        });
        steps.push(StepFile {
            name: format!("pod {p} uplinks"),
            part: Part::new("pod", Some(p.into())),
            phase: plan::UPLINKS.to_string(),
            routers: routers(&spines, &Links::All),
        });
    }
    // The first and last leaf and plane router see the whole fabric change.
    let mut watch = Vec::new();
    for role in [Role::Leaf, Role::Plane] {
        let all = of(role, None);
        watch.extend(all.first().cloned());
        watch.extend(all.last().cloned());
    }
    watch.dedup();
    PlanFile {
        format: plan::FORMAT,
        watch,
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use minijinja::value::Serde;

    #[test]
    fn plane_routers_have_no_pod() {
        let mut env = topocore::render::environment();
        env.add_template_owned("t", "{{ pod }}").unwrap();
        let t = env.get_template("t").unwrap();
        let p = Ipv6Prefix::DEFAULT;
        assert!(t.render(Serde(vars(NodeId::plane(1, 1), &p))).is_err());
        assert_eq!(t.render(Serde(vars(NodeId::leaf(3, 1), &p))).unwrap(), "3");
    }

    #[test]
    fn as_the_core_sees_it() {
        let t = fabric(&Topology::build(Sizing::from_pods(2).unwrap()));
        assert_eq!(t.roles(), ["leaf", "spine", "plane"]);
        assert_eq!(t.summary, "2 pods, 1 planes");
        let le = &t.routers[0];
        assert_eq!((le.name.as_str(), le.checked), ("le0101", true));
        let keys: Vec<&str> = le.vars.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "name",
                "role",
                "device_id",
                "group",
                "pod",
                "number",
                "loopback_v4",
                "loopback_v6",
                "workload_prefix"
            ]
        );
        assert_eq!(le.interfaces[0].peer, "sp0133");
        assert_eq!(le.interfaces[0].class, "inside");
        let fa = t.routers.iter().find(|r| r.role == "plane").unwrap();
        assert!(!fa.checked);
        assert_eq!(fa.labels[1], ("plane".to_string(), "1".to_string()));
        assert!(fa.interfaces.iter().all(|i| i.class == "uplink"));
        assert_eq!(t.links.len(), 2 * 16 * 16 + 2 * 16 * 16);
    }

    /// Workloads in the containerlab topology.
    #[test]
    fn workloads_in_topology() {
        use topocore::clab::{DEFAULT_IMAGE, render_topology};
        use topocore::lab::Kinds;
        use topocore::workloads::Kind;
        let sizing = Sizing::from_pods(2).unwrap();
        let rules = crate::placement::parse(
            "- kind: linux\n  leaves: le0101\n- kind: dual\n  attach: pair\n  leaves: le0201\n",
        )
        .unwrap();
        let topo = fabric(
            &Topology::build(sizing)
                .with_workloads(crate::placement::place(&rules, &sizing).unwrap()),
        );
        let mut kinds = Kinds::new();
        kinds.insert(
            "linux".into(),
            Kind::parse(
                "description: host\ncmd: sleep infinity\n\
                 binds:\n  setup.sh.j2: /etc/topobuild/setup.sh\n\
                 exec:\n  - sh /etc/topobuild/setup.sh\n",
            )
            .unwrap(),
        );
        kinds.insert(
            "dual".into(),
            Kind::parse("description: two links\nimage: ubuntu:24.04\n").unwrap(),
        );
        let yaml =
            render_topology("t", &topocore::settings::Settings::default(), &topo, &kinds).unwrap();
        let doc: serde_norway::Value = serde_norway::from_str(&yaml).unwrap();
        let t = &doc["topology"];
        let g = &t["groups"]["workload-linux"];
        assert_eq!(
            g["image"].as_str(),
            Some(DEFAULT_IMAGE),
            "lab image by default"
        );
        assert_eq!(g["cmd"].as_str(), Some("sleep infinity"));
        assert_eq!(g["exec"][0].as_str(), Some("sh /etc/topobuild/setup.sh"));
        let g = &t["groups"]["workload-dual"];
        assert_eq!(g["image"].as_str(), Some("ubuntu:24.04"));
        assert!(g.get("cmd").is_none() && g.get("exec").is_none());
        let n = &t["nodes"]["wk01100"];
        assert_eq!(n["group"].as_str(), Some("workload-linux"));
        assert_eq!(
            n["binds"][0].as_str(),
            Some("workloads/wk01100/setup.sh:/etc/topobuild/setup.sh:ro")
        );
        assert!(t["nodes"]["wk02100"].get("binds").is_none());
        let links: Vec<String> = t["links"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|l| {
                format!(
                    "{} {}",
                    l["endpoints"][0].as_str().unwrap(),
                    l["endpoints"][1].as_str().unwrap()
                )
            })
            .filter(|l| l.contains("wk"))
            .collect();
        assert_eq!(
            links,
            [
                "le0101:eth17 wk01100:eth01",
                "le0201:eth17 wk02100:eth01",
                "le0202:eth17 wk02100:eth02",
            ]
        );
        assert!(
            yaml.contains("2 workloads"),
            "header counts workloads:\n{}",
            &yaml[..200]
        );
    }
}
