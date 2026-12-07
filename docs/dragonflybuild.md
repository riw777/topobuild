# dragonflybuild

`dragonflybuild` builds dragonfly labs (`topology: dragonfly`): groups of
routers, every router in a group linked to every other (the local mesh),
and each router with a few global links to routers in other groups, one
link between each pair of groups. Any router reaches any other in at
most three hops: local, global, local. Its design (names, numbering,
wiring, addresses, AS numbers) is in
[dragonflybuild/definitions.txt](../dragonflybuild/definitions.txt).

This page covers what is particular to dragonfly labs. What every lab
has, whichever program builds it (the folder, the shared settings,
templates, routing sets, build/), is in [lab-format.md](lab-format.md);
the commands are in [usage.md](usage.md), where `dragonflybuild` takes
the place of `butterflybuild` (there is no `--pods`, and no workloads).

    dragonflybuild new df1                       # 36 routers: 9 groups of 4
    # edit df1/lab.yaml for the size
    dragonflybuild build df1
    dragonflybuild deploy df1
    dragonflybuild routing apply df1 ebgp-minimal
    dragonflybuild destroy df1

Every router is the edge of the fabric: there are no hosts yet, so every
router is checked. BGP and IS-IS route only on shortest paths, not the
dragonfly's usual adaptive (Valiant) routing, so a lab is about the
control plane: what happens when the one global link between two groups
fails, and how routing policy keeps paths minimal.

## Settings

Beside the settings every lab has ([lab-format.md](lab-format.md#settings-labyaml)),
lab.yaml holds the lab's size. There are no command-line overrides:
edit lab.yaml and build again.

| Setting | Default | Range | Meaning |
|---------|---------|-------|---------|
| `routers_per_group` | `4` | 2-16 | routers in each group (*a*) |
| `global_per_router` | `2` | 1-8 | global ports on each router (*h*) |
| `groups` | *a* x *h* + 1 | 2 to *a* x *h* + 1, at most 99 | groups (*G*); the default uses every global port |

With fewer groups than *a* x *h* + 1, each pair of groups still has one
global link, and each group's last global ports are left unused. When
*a* x *h* + 1 is more than 99, `groups` must be set.

The default is 36 routers. Some others, with the default number of
groups (the balanced dragonfly has *a* = 2*h*):

| *a* | *h* | Groups | Routers | Local links | Global links |
|-----|-----|--------|---------|-------------|--------------|
| 4 | 1 | 5 | 20 | 30 | 10 |
| 4 | 2 | 9 | 36 | 54 | 36 |
| 6 | 3 | 19 | 114 | 285 | 171 |
| 8 | 2 | 17 | 136 | 476 | 136 |
| 8 | 4 | 33 | 264 | 924 | 528 |

Labs are meant to stay around 256 routers. `build` warns above 512 and
refuses above 1280. A router uses *a* - 1 + *h* ports, at most 23.

## Roles and templates

There is one role, `router`, and one template, `router.conf.j2`. Routers
are named `dr[group][number]`, both padded to two: `dr0103` is router 3
of group 1, and its device id is `0103`. Routing sets have the same one
template.

## Wiring and addresses

| Link | Class | Ports | Addresses |
|------|-------|-------|-----------|
| inside a group | `local` | on router *x*, the link to router *y* is port *y* when *y* < *x*, else *y* - 1 (ports 1 to *a* - 1) | `3fff:1:[group]:[x][y]::[number]/64` (`3fff:1:01:0104::1`) |
| between groups | `global` | ports *a* to *a* + *h* - 1, handed out round-robin (below) | `3fff:2:[lower group][higher group]::[device id]/64` (`3fff:2:0102::0101`) |

Global ports: each group numbers its global ports *k* = 0, 1, ...,
router by router (router 1's first, then its second, ..., then router
2's). Global port *k* of group *i* goes to group *i* + *k* + 1, wrapping
round, so group 1 links to groups 2, 3, 4, ... in turn, and group 9 (of
9) to groups 1, 2, 3, .... At the far end it is that group's global port
*G* - 2 - *k*. In the default lab, `dr0101 eth04` goes to `dr0204 eth05`,
and `dr0102 eth05` to `dr0503 eth04`.

Loopbacks: `10.10.[group].[number]` and
`3fff:10:10:[device id]::[device id]` (`dr0103`: `10.10.1.3`,
`3fff:10:10:0103::0103`). [definitions.txt](../dragonflybuild/definitions.txt)
has the full rules and worked examples.

## Template variables

Beside those every router has ([lab-format.md](lab-format.md#template-variables)):

| Variable | Example | Meaning |
|----------|---------|---------|
| `group` | `1` | group number |
| `number` | `3` | router number in its group |

`device_id` is `0103`. A peer (`i.peer`) has the same variables, so a
template can write `i.peer.group` on a global link.

The whole topology: `groups` (as built, with the default filled in),
`routers_per_group`, `global_per_router`.

Labels (containerlab, routers.json): `role` (`router`) and `group`. So
`labexec df1 label:group=2 -c 'show bgp summary'` runs a command on
every router of one group ([labexec.md](labexec.md)).

## Bring-up order

`routing apply` brings routing up in steps; `routing plan` lists them:

    18 steps for df1 (36 routers):
        1. group 1 local: 4 router (local links)
        2. group 1 uplinks: 4 router (all links)
        3. group 2 local: 4 router (local links)
        4. group 2 uplinks: 4 router (all links)
        ...

The part is `group` (numbered), so `--only` takes `group`, `group2` or
`group1-3`. Each group comes up in two phases: `local` (its mesh), then
`uplinks` (its global links, joining it to the groups before it), which
`--no-uplinks` leaves out. `routing clear` goes one group at a time,
the last group first.

Each step waits for the lab to settle, so a lab of *G* groups takes 2*G*
waits: with IS-IS's 40-second quiet time that is minutes, not seconds
(see the times below). `--batches all` applies everything in one step.

The check at the end of `routing apply` asks every router for a route
to every other router's loopback.

## Routing sets in the baseline starter

| Set | What it shows |
|-----|---------------|
| `isis` | IS-IS only: level 2, point-to-point links, loopbacks advertised. Paths are minimal while the network is whole; when a global link fails, traffic goes round through a third group |
| `ebgp-minimal` | each group one AS: iBGP on the local mesh, eBGP on the global links, and each router advertises on its global links only its own group's routes. No path crosses more than one global link: when the link between two groups fails, those two groups lose each other |

`ebgp-minimal` numbers each group's AS `65005.[group]00`, in dotted form
(group 1 is `65005.100`, group 17 `65005.1700`). The group is already a
full mesh, so iBGP needs no route reflectors; each router sets
`next-hop-self` toward its group, because nothing inside the group knows
the far end of a global link. The filter toward other groups permits an
empty AS path (`^$`), which is what the group itself originates, at
whichever of its routers.

Knobs (`--var name=value`):

| Knob | Sets | Default | Meaning |
|------|------|---------|---------|
| `ipv4_loopbacks` | `ebgp-minimal` | `true` | also carry the IPv4 loopbacks, over the IPv6 sessions |
| `advertise_passive_only` | `isis` | `true` | advertise only the loopbacks |
| `hello_multiplier` | `isis` | unset | IS-IS hello multiplier on every link |
| `bmp`, `bmp_monitor` | `ebgp-minimal` | `false` | BMP to `bmp` workloads; dragonfly labs have no workloads yet, so these do nothing |

Measured on a 32-CPU host (2026-12-07): a 12-router lab (*a* 3, *h* 1,
4 groups) came up with `ebgp-minimal` in about 3 minutes and with
`isis` in about 12; a 20-router lab (*a* 4, *h* 2, 5 groups) in about 4
and 15. Most of it is waiting for each step to settle. Applying a set
again changed nothing.

## Testing

`cargo test` checks every worked example in definitions.txt, checks the
global wiring at every size (one link per pair of groups, ports in
order, every address used once), builds labs, and renders both routing
sets. Whether the sets work is checked on a deployed lab:

    python3 -I dragonflybuild/tests/live.py                     # every set, both sizes
    python3 -I dragonflybuild/tests/live.py --sizes full --sets isis --keep

It deploys two small labs in turn (one using every global port, one
leaving some unused; its own address block and management subnet),
applies each set, checks that every router reaches every other router's
loopback, pings, then takes down the global link between groups 1 and
2: with `ebgp-minimal` the two groups must lose each other and nothing
else; with `isis` everything must still be reached. It brings the link
back, applies each set again expecting no change, and destroys the lab.
