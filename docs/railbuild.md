# railbuild

`railbuild` builds rail labs (`topology: rail`): the network of an AI
training cluster, where the edge is the servers' NICs rather than a
router above them. NIC *r* of every server in a group connects to that
group's rail switch *r*; an optional fabric tier joins the rail switches,
once per plane. Its design (names, numbering, wiring, addresses, AS
numbers) is in [railbuild/definitions.txt](../railbuild/definitions.txt).

This page covers what is particular to rail labs. What every lab has,
whichever program builds it (the folder, the shared settings, templates,
routing sets, build/), is in [lab-format.md](lab-format.md); the
commands are in [usage.md](usage.md), where `railbuild` takes the place
of `butterflybuild` (there is no `--pods`, and no workloads).

    railbuild new ai1                    # 88 routers: 2 groups, 2 planes
    # edit ai1/lab.yaml for the size and variant
    railbuild build ai1
    railbuild deploy ai1
    railbuild routing apply ai1 ebgp-2-nic-filter
    railbuild destroy ai1

## Variants

There are three, and the variant isn't a setting of its own: it follows
from `planes` and `fabric_per_plane`.

| Variant | Settings | What it is |
|---------|----------|------------|
| rail-only | `fabric_per_plane: 0` (and `groups: 1`) | NICs and rail switches only. Rails meet only inside the servers, over the server links |
| rail-optimized | `planes: 1` | rail switches with uplinks to a fabric tier |
| multi-plane | `planes: 2`-`8` | rail-optimized, once per plane: each NIC port goes to a different plane, and the planes meet only at the NICs |

## Settings

Beside the settings every lab has ([lab-format.md](lab-format.md#settings-labyaml)),
lab.yaml holds the lab's size. There are no command-line overrides:
edit lab.yaml and build again.

| Setting | Default | Range | Meaning |
|---------|---------|-------|---------|
| `groups` | `2` | 1-16 | groups of servers sharing rail switches (scalable units); 1 when `fabric_per_plane` is 0 |
| `servers_per_group` | `8` | 1-32 | servers in each group |
| `nics_per_server` | `4` | 1-8 | NICs in each server, one per rail |
| `planes` | `2` | 1-8 | ports per NIC toward the switches, one per plane |
| `fabric_per_plane` | `4` | 0-16 | fabric routers in each plane; 0 makes a rail-only lab |
| `server_links` | true for rail-only, else false | | link each server's NICs to each other |

The default is a multi-plane lab of 88 routers (64 NICs, 16 rail
switches, 8 fabric routers). Some others:

| Lab | groups | servers | NICs | planes | fabric | Routers |
|-----|--------|---------|------|--------|--------|---------|
| multi-plane, 8 NICs per server | 4 | 8 | 8 | 2 | 8 | 336 |
| rail-optimized | 4 | 16 | 4 | 1 | 8 | 280 |
| rail-only, with server links | 1 | 32 | 8 | 1 | 0 | 264 |

Labs are meant to stay around 256 routers. `build` warns above 512 and
refuses above 1280, and refuses any size that would need more than 64
ports on a device: a rail switch uses `servers_per_group +
fabric_per_plane`, a fabric router `groups x nics_per_server`.

## Roles and templates

| Role | What it is | Routers | Template |
|------|------------|---------|----------|
| `leaf` | a server's NIC: an FRR node, the edge of the fabric | `le[group][server][rail]` (`le01031`: group 1, server 3, NIC 1) | `leaf.conf.j2` |
| `spine` | a rail switch, one per plane, group and rail | `sp[plane][group][rail]` (`sp2034`) | `spine.conf.j2` |
| `fabric` | a fabric router; none in rail-only | `fa[plane][number]` (`fa0101`) | `fabric.conf.j2` |

A server isn't a node: it is a label on its NICs, and its id is its
group and number (`0103`). Routing sets have the same three templates.

## Wiring and addresses

| Link | Class | Ports | Addresses |
|------|-------|-------|-----------|
| NIC to rail switch | `rail` | NIC port *p* goes to plane *p*; on the rail switch, the port is the server's number in its group | `3fff:1:[rail switch id]:[server id]::/64` |
| rail switch to fabric | `uplink` | rail switch port *servers + u* goes to fabric router *u*; on the fabric router, `(group - 1) x nics + rail` | `3fff:2:[rail switch id]:[fabric id]::/64` |
| NIC to NIC in a server | `server` | after the plane ports, in the other NIC's rail order | `3fff:3:[server id]:[rail][rail]::/64` |

Loopbacks: NICs `10.[group].[server].[rail]` and
`3fff:10:10:[server id]::[rail]` (a server's NICs share a /64); rail
switches `10.[20 + plane].[group].[rail]`; fabric routers
`10.30.[plane].[number]`. [definitions.txt](../railbuild/definitions.txt)
has the full rules and worked examples.

Server links stand in for the paths inside a real server (PCIe, NVLink)
that carry traffic between rails. Without them a rail-only lab's rails
can't reach each other at all.

## Template variables

Beside those every router has ([lab-format.md](lab-format.md#template-variables)):

| Variable | Roles | Example | Meaning |
|----------|-------|---------|---------|
| `group` | all but fabric | `1` | group number |
| `server` | leaf | `3` | server number in its group |
| `server_id` | leaf | `0103` | the server's id: group and server, padded |
| `rail` | leaf, spine | `1` | rail number |
| `plane` | spine, fabric | `2` | plane number |
| `number` | fabric | `1` | fabric router number in its plane |

`device_id` is `01031` for a NIC, `2034` for a rail switch, `0101` for a
fabric router. A peer (`i.peer`) has its own role's variables, so a NIC
template can write `i.peer.plane` on a rail link and `i.peer.rail` on a
server link.

The whole topology: `groups`, `servers_per_group`, `nics_per_server`,
`planes`, `fabric_per_plane`, `server_links` (as built, with the default
filled in) and `variant` (`rail-only`, `rail-optimized` or
`multi-plane`).

Labels (containerlab, routers.json): `role`; NICs also have `group`,
`server` (its id) and `rail`; rail switches `group`, `rail` and `plane`;
fabric routers `plane`. So `labexec ai1 label:server=0103 -c 'show ip route'` runs a
command on every NIC of one server ([labexec.md](labexec.md)).

## Bring-up order

`routing apply` brings routing up in steps; `routing plan` lists them:

    5 steps for ai1 (88 routers):
        1. fabric: 8 fabric (all links)
        2. group 1 rails: 32 leaf (all links), 8 spine (rail links)
        3. group 1 uplinks: 8 spine (all links)
        4. group 2 rails: 32 leaf (all links), 8 spine (rail links)
        5. group 2 uplinks: 8 spine (all links)

The parts are `fabric` (in steps of at most 32 routers) and `group`
(numbered), so `--only` takes `fabric`, `group`, `group2` or `group1-3`.
Each group comes up in two phases: `rails` (its NICs, and its rail
switches toward the NICs), then `uplinks` (its rail switches toward the
fabric), which `--no-uplinks` leaves out. A rail-only lab has one step.
`routing clear` goes one group at a time, fabric routers last.

The check at the end of `routing apply` asks every NIC for a route to
every other router's loopback. The rail switches and fabric routers
aren't checked: with the usual filters they don't learn everything, and
don't need to.

## Routing sets in the baseline starter

| Set | What it shows |
|-----|---------------|
| `isis` | IS-IS only: level 2, point-to-point links, loopbacks advertised |
| `ebgp-0-unique-as` | eBGP only, every router in its own AS, and NICs pass on every route they learn: in a multi-plane lab every NIC is transit between the planes. Small labs only |
| `ebgp-1-fabric-as` | hunt reduction stage 1: the fabric routers of each plane share one AS |
| `ebgp-2-nic-filter` | stages 1-2: also each NIC advertises to its rail switches only its own routes and its server-mates' own routes, and to its server-mates only its own and what its rail switches sent. No NIC is transit between planes, and in a rail-only lab each server still joins its rails. The best-practice set |
| `ebgp-x-group-as` | done wrong on purpose: as `ebgp-2-nic-filter`, but each group's rail switches share one AS per plane. Traffic between rails in a group has to cross a second rail switch, which rejects the route as a loop, so NICs miss the other rails of their own group (unless server links carry it). Rail-only labs are unaffected |

The eBGP sets number ASes as definitions.txt says, in dotted form: NICs
`65003.[device id]` (`le01031` is `65003.1031`), rail switches
`65002.[device id]`, fabric routers `65001.[device id]0`, or
`65001.[plane]000` where a plane's share one. Rail switches don't share
an AS in any of the best-practice steps: a NIC meets only its own rail
switch, so sharing breaks reach between rails (as `ebgp-x-group-as`
shows).

Knobs (`--var name=value`):

| Knob | Sets | Default | Meaning |
|------|------|---------|---------|
| `server_links` | all | `true` | run the routing on the links inside servers, when the lab has them; `false` keeps it off them (a rail-only lab then can't reach across rails) |
| `ipv4_loopbacks` | eBGP | `true` | also carry the IPv4 loopbacks, over the IPv6 sessions |
| `advertise_passive_only` | `isis` | `true` | advertise only the loopbacks |
| `hello_multiplier` | `isis` | unset | IS-IS hello multiplier on every link |
| `bmp`, `bmp_monitor` | eBGP | `false` | BMP to `bmp` workloads; rail labs have no workloads yet, so these do nothing |

Measured on small labs (one of each variant, about 20-30 routers, on a
32-CPU host), every set came up in steps in under three minutes for the
eBGP sets and about eight for IS-IS (most of it waiting for each step to
settle), and applying it again changed nothing.

## Testing

`cargo test` checks every worked example in definitions.txt, builds a lab
of each variant, and renders every routing set with the AS numbers and
filters above. Whether the sets work is checked on a deployed lab:

    python3 -I railbuild/tests/live.py                     # every set on each variant
    python3 -I railbuild/tests/live.py --variants rail-only --sets isis --keep

It deploys a small lab of each variant in turn (its own address block
and management subnet), applies each set, checks that every NIC reaches
every other router's loopback (for `-x-` sets, that NICs fall short
where they should), pings, applies each set again expecting no change,
and destroys the lab.
