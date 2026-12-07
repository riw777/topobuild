# Design note: a core library shared by several topology tools

Status: reviewed 2026-12-06 (decisions at the end). Steps 1 and 2 done
2026-12-06: see "Step 1 as built" and "Step 2 as built", which
supersede the sketches above them where they differ.

## Why

topobuild builds one shape: the five-stage butterfly (pods of leaves and
spines, joined by planes). The next shapes are rail and multi-plane Clos
fabrics, and later perhaps a dragonfly. Most of topobuild doesn't depend
on the shape: the lab folder, rendering, containerlab files, deploy and
destroy, logs, workloads, routing sets and the staged apply, the checks,
labexec, routegen. About 2,300 of its 9,400 lines do: `topology.rs`,
`sizing.rs`, most of `plan.rs`, workload placement in `workloads.rs`, and
the butterfly parts of `render.rs` (plus the starter templates).

The proposal: split the repository into a Cargo workspace.

| Crate | Holds |
|---|---|
| `topocore` (library, in `core/`) | everything that doesn't depend on the shape |
| `topobuild` (binary) | the butterfly: its sizing, names, addressing, links and bring-up order |
| a Clos tool (binary; name open) | rail-only, rail-optimized and multi-plane Clos |
| `labexec`, `routegen` (binaries) | as now, on the core only |

Each tool is a small crate that describes its shape through one interface
and gets every command (`new`, `build`, `deploy`, `routing apply`,
`check`, ...) from the core. A lab folder keeps saying which tool built
it (`topology:` in lab.yaml, already there).

## The rule: the build writes everything later commands need

Today `routing apply` works out its steps from `routers.json` with
butterfly knowledge (roles `plane`, `leaf`, the `pod` field, links "to a
leaf"). In the split, the tool's knowledge is used once, at `build`, and
written into the build folder:

- `build/routers.json`: every node, as now, plus labels and each
  interface's link class;
- `build/plan.json` (new): the bring-up steps.

`routing apply`, `routing clear`, `check` and `reach` then read only
those files, so they are core code and work the same for every tool. A
lab folder also stays self-describing: anyone can see from `plan.json`
what order a tool chose.

## What a tool provides

```rust
pub trait Fabric {
    /// The tool's section of lab.yaml (sizes, variant), checked.
    type Settings: DeserializeOwned;
    fn validate(settings: &Self::Settings) -> Result<()>;

    /// Nodes, links and host ports.
    fn topology(settings: &Self::Settings, prefix: &Ipv6Prefix) -> Result<Topology>;

    /// Bring-up steps for `routing apply`, in order.
    fn plan(topo: &Topology) -> Vec<Step>;

    /// Extra template variables for the whole lab and for each node
    /// (the butterfly's `pods`, `planes`, `spines_per_plane`, ...).
    fn lab_vars(settings: &Self::Settings) -> serde_json::Map<String, Value>;
    fn node_vars(node: &Node) -> serde_json::Map<String, Value>;

    /// Starter sets shipped with the tool (templates, routing sets).
    fn starters() -> &'static [Starter];
}
```

Teardown is not part of the interface: the core derives it (below).

### Nodes

```rust
pub struct Node {
    pub name: String,            // tool's naming: le0101, sp0133, srv0103, ...
    pub role: String,            // also picks the template: <role>.conf.j2
    pub labels: BTreeMap<String, String>,  // role plus pod=2, plane=4, group=7, rail=3 ...
    pub device_id: String,
    pub loopback_v4: Ipv4Addr,
    pub loopback_v6: Ipv6Addr,
    pub interfaces: Vec<Interface>,
    pub host_ports: Vec<HostPort>,         // where workloads may attach
    pub checked: bool,                     // `reach` asks this node for every loopback
}
```

Roles and labels are plain strings, so the core never matches on a
butterfly role. Labels already exist (containerlab labels, labexec's
`label:`); they become the one way the core and the user pick nodes.

### Links

```rust
pub struct Interface {
    pub port: u32,
    pub ipv6: String, pub prefix_len: u8,
    pub peer: String, pub peer_port: u32, pub peer_ipv6: String,
    pub class: String,           // butterfly: "inside", "uplink"
}
```

Addressing stays with the tool (it already differs by shape), but the
core checks the result: every link's two ends in one subnet, no address
used twice, no port above the node's port count.

The **link class** is new. It replaces `Links::ToRole("leaf")`, which
says "links whose far end is a leaf", with a name the tool gives each
link. Templates see it as `interface.class`, so a routing set can treat
classes differently (different timers on global links in a dragonfly,
say) without knowing the shape.

### Steps

```rust
pub struct Step {
    pub name: String,                   // "pod 3 inside"
    pub part: Part,                     // what --only picks, and teardown's unit
    pub routers: Vec<(String, Active)>, // node name, links with routing
}
pub struct Part { pub kind: String, pub number: Option<u64> }  // planes; pod 3
pub enum Active { All, Classes(Vec<String>) }
```

What the core does with them, for any tool:

- `--only KIND`, `--only KINDN`, `--only KINDN-M`: keep steps of those
  parts (`--only planes`, `--only pod3`, `--only group2-5`). The grammar
  is the core's; the kinds are the tool's.
- `--no-uplinks` becomes `--skip-class CLASS` (`--no-uplinks` stays as
  the butterfly's spelling of `--skip-class uplink`).
- `--batches all`, `changes_first`, `merge`, applied.json, the per-step
  log and settle: unchanged, since they already work on routers and
  links, not on pods.
- Teardown: the parts in reverse order of their first step, each part
  cleared in one step. For the butterfly that is exactly today's order
  (last pod first, planes last, in chunks).

### Host ports and workloads

Workloads move into the core. A tool says which nodes have host ports
and how many (butterfly: each leaf's 16 down ports); `workloads.yaml`
picks nodes by labels instead of by pod and leaf numbers:

```yaml
# today
- kind: linux
  leaves: all
# with labels
- kind: linux
  nodes: label:role=leaf          # labexec's selection grammar
```

The old keys stay as the butterfly's shorthand for the label form. Two
things stay with the tool: which nodes pair up for `attach: pair`
(butterfly: le01 with le02, ...) and the workload names (butterfly:
`wk<pod><number>`), so `HostPort` carries a pair partner and the tool
gets a naming hook. A
tool with no host ports (a rail fabric whose servers are the edge) gets
no workload machinery at all, and `workloads.yaml` is an error there.

## Checking the interface on paper

### Butterfly (today)

| | |
|---|---|
| Roles | leaf, spine, plane |
| Labels | role; pod (leaf, spine); plane (plane) |
| Classes | `inside` (leaf-spine), `uplink` (spine-plane) |
| Steps | planes in chunks of 32 (all links; nothing forms yet); per pod: `pod N inside` (leaves All, spines Classes[inside]); `pod N uplinks` (spines All) |
| Host ports | leaves, 16 each |
| Checked | leaves |

Nothing is lost. The first move (below) is to produce exactly today's
configs, topology and step order through this interface.

### Rail and multi-plane Clos

From the drafts (FARE, DPF, the AI fabric terminology drafts) and the MRC
paper: servers with N NICs are the edge; NIC *r* of every server in a
group (scalable unit) goes to rail switch *r* of that group.

- **Rail-only**: just servers and rail switches (three stages counting
  NIC, switch, NIC). Groups meet only through servers.
- **Rail-optimized**: rail switches have uplinks to a shared spine layer.
- **Multi-plane** (MRC): each NIC plane has its own spines; planes meet
  only at servers.

| | |
|---|---|
| Roles | leaf (a NIC: an FRR node; a server holds several), spine (rail switch), and a tier above the spines in the five-stage variants (name to settle in the definitions document) |
| Labels | role; server; group; rail; plane (multi-plane) |
| Classes | `rail` (leaf-spine), `uplink` (spine-upper tier) |
| Steps | upper tier first (if any); per group: `group N rails` (leaves All, spines Classes[rail]); `group N uplinks` (spines All) |
| Host ports | none: the leaves are the edge |
| Checked | leaves |

Same shape of plan as the butterfly. The interface needs nothing more.
A server is a label grouping its NICs (leaves), not a node. Whether the
NICs of one server are linked to each other (standing in for the path
through the server, which decides whether rail-only groups and rails
can reach each other at all) is for the definitions document; if they
are, it is one more link class (`server`).

Settings, roughly: `nics_per_server` (= rails), `servers_per_group`,
`groups`, `spines_per_plane` (0: rail-only), `spines_shared` (true:
rail-optimized, false: multi-plane). Labs stay small: about 256 nodes,
512 at most.

### Dragonfly (the test of the interface)

Groups of routers, fully meshed inside the group; each router also has
global links to routers in other groups; hosts hang off every router.

| | |
|---|---|
| Roles | router |
| Labels | role; group |
| Classes | `local` (in-group mesh), `global` (between groups) |
| Steps | per group: `group N local` (Classes[local]); then `globals` in chunks (All) |
| Host ports | every router, p each |
| Checked | every router |

This fits too: one role is fine because nothing in the core keys on
role names; the full mesh and the global wiring are only links with
classes; hosts are host ports. What the interface does *not* give a
dragonfly is its usual non-minimal (Valiant) routing: BGP and IS-IS
route minimally, so a dragonfly lab tests control-plane behaviour
(convergence, path counts, failure reaction) rather than adaptive
routing. That is a limit of the routing protocols, not of the split.

The dragonfly also shows what must *not* stay butterfly-specific: the
`reach` check today asks nodes with role `leaf`; it becomes "nodes with
`checked`". The workload naming (`wk<pod><leaf><port>`) becomes the
tool's, through the node name plus port.

## Order of work

1. **Interface, butterfly behind it, no behaviour change** (done). Add
   `Topology`/`Node`/`Interface`/`Step` as above inside the one crate;
   make the butterfly produce them; write `plan.json`; switch apply,
   teardown, check and reach to read them. The test: every existing test
   passes, and a 2-pod lab builds to byte-identical configs and topology
   and applies in the same steps.
2. **Move the general code into the core crate** (done): a workspace, the core
   library, `topobuild` as a thin binary, labexec and routegen on the
   core.
3. **Start the Clos tool**: its definitions document first (as
   definitions.txt was for the butterfly), then sizing, names and
   addressing, then a starter set.

Dragonfly stays a paper check until the Clos tool works.

## Step 1 as built

In the one crate, with no change in what a lab builds or how it
applies: a 2-pod and a 3-pod lab with workloads built to identical
configs, workload files and topology; every routing set rendered the
same; every step of `routing apply` and `clear`, for six selections,
activated the same links on every router; and a live 2-pod lab applied,
cleared a pod, re-applied and switched sets as before.

- **`fabric.rs`** (core): `Topology { kind, summary, prefix, lab_vars,
  routers, links, workloads, plan }`; `Router { name, role, labels,
  checked, vars, interfaces }`; `Interface { port, ipv6, prefix_len,
  peer, peer_port, peer_ipv6, class }`; `Workload` likewise. Peers are by
  name; `vars` is what templates see of a node (and of it as a `peer`),
  an ordered map the tool fills (serde_json `preserve_order`).
- **The interface is data, not a trait.** `butterfly::build(lab,
  settings)` returns a `fabric::Topology`; everything after it takes only
  that. A trait can come in step 2 if the tool crates need one.
- **`butterfly.rs`**: converts its `topology::Topology` (names, numbers,
  addresses, links, still in topology.rs, sizing.rs) and owns its
  identity (`RouterVars`), labels and step order.
- **Steps have a phase** instead of the proposed `--skip-class`:
  `--no-uplinks` leaves out steps with phase `uplinks` (as before, it
  leaves the planes step alone, which a class filter would not).
- **`plan.json` also has `watch`**: the routers asked for route counts
  after every step (butterfly: first and last leaf and plane router).
- `--only` takes any part kind in the plan; a bare kind picks every part
  of it (`--only pod`). Unknown parts are an error when the plan is
  read, not when the arguments are parsed.
- `routers.json` gained `labels`, `checked` and each interface's
  `class`; templates see `class` too. `routing plan` says "16 spine
  (inside links)" where it said "(links to leaf routers)".
- `reach` asks the routers marked `checked`.

Still butterfly-specific in the core, for step 2 (or the Clos tool) to
move: the settings (`pods`, `--pods`), workload placement
(`workloads.yaml`'s `leaves:` and `attach: pair`, workloads.rs), the
starter and its required templates (`leaf`, `spine`, `plane`), and the
butterfly words in `reach`, `check` and some messages and docs.

## Step 2 as built

A Cargo workspace; the core can't name the butterfly (the compiler
checks), and a 2-pod and a 3-pod lab with workloads still build and
render exactly as before step 1 (routers.json and plan.json as after
it).

- `core/`, crate `topocore`: everything general, plus `cli` (the whole
  command line) and the `labexec` and `routegen` programs
  (`cargo install --path core`).
- `topobuild/`, crate `topobuild`: `butterfly` (settings, conversion,
  step order), `topology`, `sizing`, `placement` (workloads.yaml),
  `starters` (built from `topobuild/starters/`), and a `main.rs` of one
  line: `topocore::cli::main::<Topobuild>()`. Its tests and fixtures are
  in `topobuild/tests/`.
- **`cli::Tool`** is what a tool gives the command line: `NAME`,
  `TOPOLOGY`, help text, `BuildArgs` (clap options flattened into
  `build`: the butterfly's `--pods`), its starters and default, a new
  lab's lab.yaml, and `topology(lab, settings, args) ->
  fabric::Topology`. `build` refuses a lab whose `topology:` is another
  tool's.
- **Settings**: the core reads `topology`, `image`, `ipv6_prefix`,
  `mgmt_ipv4` and `management`; every other key is kept for the tool
  (`Settings::tool`), which reads its own type from it
  (`tool_settings`, unknown keys rejected). So a bad `pods` or a typo is
  now reported by `build`, not by every command that opens the lab.
- **Required files**: a lab needs `daemons` and `vtysh.conf` when opened,
  and `<role>.conf.j2` for each role its topology has when built; a
  routing set needs `set.yaml` when opened, and a template for each role
  in the built lab when rendering (missing ones reported together). The
  core no longer lists leaf, spine and plane anywhere.
- Routing templates see every top-level value of routers.json but
  `format`, `image`, `routers` (and get `workloads`), instead of a fixed
  list naming pods and planes.

Still butterfly-flavoured in the core: some help text and docs (routing
apply's help describes planes and pods), `--no-uplinks` (a phase name
the butterfly uses), and docs/ (shared, but written for topobuild).
docs/ and definitions.txt stay at the top for now.

## Step 3 as built

`railbuild/`, crate `railbuild`, written to the reviewed
`railbuild/definitions.txt` with no change to the core: the interface
from steps 1 and 2 was enough.

- `sizing`: `RailSettings` (lab.yaml's groups, servers_per_group,
  nics_per_server, planes, fabric_per_plane, server_links) checked into
  a `Size`: ranges, rail-only needs one group, at most 64 ports per
  device, a warning above 512 routers and a refusal above 1280. The
  variant follows from the size.
- `topology`: `Node` (NIC, rail switch, fabric router) with its name,
  device id, loopbacks, labels and template vars; the links with ports,
  addresses and classes (rail, uplink, server); the bring-up order
  (fabric in steps of 32, then per group its rails and its uplinks);
  and the conversion to `fabric::Topology` (NICs are the checked
  routers; no workloads).
- `starters`: baseline, with base templates for leaf, spine and fabric,
  an IS-IS set (level 2, point-to-point, a `server_links` knob that
  keeps IS-IS off the links inside servers), and four eBGP sets
  (2026-12-07): ebgp-0-unique-as, ebgp-1-fabric-as, ebgp-2-nic-filter
  (NICs pass on only their own and their server-mates' routes) and
  ebgp-x-group-as (done wrong: a group's rail switches share an AS).
- Tests: every worked example in definitions.txt, counts and ports for
  each variant, the plan; `new`, `build` and IS-IS render for each
  variant; `railbuild/tests/live.py` deploys each variant and checks
  reach.

Live (2026-12-06): a 28-router multi-plane, a 22-router rail-optimized
and a 20-router rail-only lab each came up with IS-IS in steps, every
NIC reaching every loopback; re-applying changed nothing.

What the routing sets beyond IS-IS should be (AS numbering per tier) is
left to the routing stage, as definitions.txt says.

## Renames (2026-12-07)

The butterfly tool's folder, crate and program are now `butterflybuild`,
beside `railbuild`; `topobuild` names only the project (and the paths
used inside containers, /etc/topobuild and /tmp/topobuild, which existing
labs' workload kinds bind). Earlier sections keep the old name. The butterfly's
definitions.txt moved into `butterflybuild/`, as railbuild's is in
`railbuild/`.

The Clos tool is now `railbuild` (topology `rail`): every lab it builds
is wired by rails (NIC r of each server to rail switch r), which a
classic leaf-spine is not (a server's NICs all go to one top-of-rack
leaf or a leaf pair, and servers are workloads). `closbuild` is left
free for such a tool later.

## Dragonfly as built (2026-12-07)

`dragonflybuild/`, crate `dragonflybuild` (topology `dragonfly`), written
to `dragonflybuild/definitions.txt` with no change to the core, as the
paper check above expected. What changed from that check:

- No hosts in the first version: every router is the edge and is
  checked. Hosts on every router can come later as workloads.
- The steps: a separate `globals` part holding every router doesn't fit
  the derived teardown, which clears part by part, each part's routers
  at once (the `globals` part, cleared first, would take routing off
  every router). Instead each group is one part with two phases:
  `group N local` (Classes[local]) then `group N uplinks` (All), so a
  group's global links join it to the groups before it, `--no-uplinks`
  leaves the groups apart, and clearing goes one group at a time.
- Global wiring: one arrangement, round-robin (global port k of group i
  to group i + k + 1); others are for later.
- Routing sets: `isis` and `ebgp-minimal` (an AS per group, iBGP with
  next-hop-self on the local mesh, only the group's own routes (^$) on
  global links). No ladder: the dragonfly's interest is minimal routing
  and what a failed global link does.

Live (2026-12-07): a 12-router and a 20-router lab, both sets: full
reach; with the global link between groups 1 and 2 down, `ebgp-minimal`
lost exactly those two groups' routes to each other and IS-IS went
round through a third group; re-applying changed nothing.

## Decisions (review, 2026-12-06)

1. One workspace, kept so it can be split into repositories later if
   that proves necessary (so: no reaching into another crate's
   internals; tools use only the core's public interface).
2. The core lives in `core/`. Its crate can't be named `core`: that is
   Rust's own built-in crate, and every derive macro (serde, clap)
   writes `::core::...` paths, so the name would clash. It is `topocore`
   unless you'd rather another.
3. Clos names: `leaf` and `spine` for now, the leaf being a NIC
   installed in a server (a server may hold several). The upper tier's
   name, the label for servers and device IDs go in the definitions
   document.
4. Sizes: labs of about 256 nodes, 512 at most; most of these fabrics
   are small outside the largest operators.
5. Multi-plane is the main target; rail-only must be supported too
   (rail-optimized comes almost free between them).
6. SRv6 and MRC packet spraying: left for later research (it isn't known
   whether any virtual image does MRC-style spraying). The Clos tool
   builds the topology only.
