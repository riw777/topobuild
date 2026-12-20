# butterflybuild

`butterflybuild` builds butterfly labs (`topology: butterfly`): a
five-stage Clos of pods (leaves and spines) joined by planes of fabric
routers, from 2 to 32 pods (80 to 1,280 routers), with optional workloads
(hosts) on the leaves. Its design (names, numbering, wiring, addresses,
AS numbers) is in
[butterflybuild/definitions.txt](../butterflybuild/definitions.txt).

This page covers what is particular to butterfly labs. What every lab
has, whichever program builds it (the folder, the shared settings,
templates, routing sets, build/), is in [lab-format.md](lab-format.md);
the commands are in [usage.md](usage.md).

## Settings

Beside the settings every lab has ([lab-format.md](lab-format.md#settings-labyaml)):

| Setting | Default | Meaning |
|---------|---------|---------|
| `pods`  | `2`     | number of pods, 2-32; planes are calculated |

`butterflybuild build --pods N` overrides it for one build.

## Addresses

With another `ipv6_prefix` the first two groups change and nothing else.
With `3fff:100::/24`:

| Address | Default block | `3fff:100::/24` |
|---|---|---|
| le0101 to sp0133 link | `3fff:1:0133:0101::0101` | `3fff:101:0133:0101::0101` |
| sp0133 loopback | `3fff:10:10:0133::0133` | `3fff:110:10:0133::0133` |
| management network | `3fff:99:99::/48` | `3fff:199:99::/48` |

The second group's low 8 bits say what kind of address it is (1
leaf-spine, 2 spine-plane, 3 leaf-workload, 10 and 11 router loopbacks,
12 workload loopbacks, 99 management).

Workloads (see [Workloads](#workloads)) are named `wk[pod][number]`, with
numbers 100-999 in each pod (`wk01100`). Their IPv4 loopbacks are
`10.12.[pod].[number - 100]`, so only workloads 100-355 in a pod can have
one: at most 256 per pod.

## Roles and templates

| Role    | Routers | Template |
|---------|---------|----------|
| `leaf`  | `le[pod][number]`, 16 per pod (`le0101`) | `leaf.conf.j2` |
| `spine` | `sp[pod][number]`, numbers 33-48 (`sp0133`) | `spine.conf.j2` |
| `plane` | `fa[plane][number]` (`fa0101`) | `plane.conf.j2` |

Routing sets have the same three templates.

## Template variables

Beside those every router has ([lab-format.md](lab-format.md#template-variables)):

| Variable      | Example | Meaning |
|---------------|---------|---------|
| `group`       | `1`     | pod number (leaf, spine) or plane number (plane) |
| `pod`         | `1`     | pod number; leaf and spine only |
| `plane`       | `2`     | plane number; plane routers only |
| `number`      | `33`    | router number: leaf 1-16, spine 33-48, plane 1-16 |
| `workload_prefix` | `3fff:3:0101::/48` | leaf only: its workload block, with prefix length; every workload subnet behind the leaf falls inside it |

`device_id` is the group and number, each padded to two digits (`0133`).
Using `pod` on a plane router is an error (it has none).

The whole topology: `pods` (`8`), `planes` (`4`), `spines_per_plane`
(`4`: spines from each pod in each plane).

Interfaces: only links to other routers are listed; leaf ports 17-32
(workloads, listed in `workload_ports` instead) and unused plane router
ports are left out. Link classes: `inside` (leaf-spine), `uplink`
(spine-plane), `host` (leaf-workload, in `workload_ports`).

Labels (containerlab, routers.json): `role`, then `pod` (leaves, spines,
workloads) or `plane` (plane routers), and `workload-kind` on workloads
(`docker ps --filter label=pod=2`).

## Bring-up order

`routing apply` goes: the plane routers (part `planes`, in steps of at
most 32), then for each pod (part `pod`, numbered) its inside (phase
`inside`: leaves, and spines toward the leaves), then its uplinks (phase
`uplinks`: spines toward the planes). So `--only planes,pod1-2` and
`--no-uplinks` work as in [usage.md](usage.md#applying-part-of-the-lab).
`routing clear` goes one pod at a time, plane routers last.

## Routing sets in the baseline starter

| Set | What it shows |
|-----|---------------|
| `isis` | IS-IS only: level 2, point-to-point links, loopbacks advertised (knobs: `advertise_passive_only`, `plane_spf_tuning`, `hello_multiplier`) |
| `isis-tuned` | the same as `isis`, with timers tuned on every router: LSPs generated after 5 s instead of 30, refreshed about every 18 hours instead of every 15 minutes, and SPF back-off (RFC 8405). Meant for comparing with `isis` at scale, where the default timers kept ~11 CPUs busy at rest on 16 pods. Not yet measured |
| `ebgp-0-unique-as` | eBGP only, every router in its own AS: no path hunting reduction. For small and mid-sized labs. At 16 pods it comes up (in steps, pods converging one by one) but can't be taken down or switched: one pod leaving set off fabric-wide path hunting that used a 32-CPU host fully for over 6 minutes |
| `ebgp-1-pod-spine-as` | hunt reduction stage 1: all spines in a pod share one AS |
| `ebgp-2-plane-as` | stages 1-2: also all plane routers in a plane share one AS |
| `ebgp-3-leaf-filter` | stages 1-3: also every leaf has an outbound `^$` AS path filter, so leaves never act as transit |
| `ebgp-overlay-spines` | an eBGP overlay on top of an IS-IS set (`routing apply mylab isis ebgp-overlay-spines`, or with `isis-tuned`). Sessions follow the fabric (leaf to spine to plane router) but run between IPv6 loopbacks, which IS-IS carries (`update-source lo`, `ebgp-multihop`). It carries each leaf's workload block (`workload_prefix`, held up by a blackhole static route), not the loopbacks. It uses the same AS numbers and hunt controls as `ebgp-3-leaf-filter` (knob: `ebgp_multihop`, default 2) |

The eBGP sets use the AS numbers in [definitions.txt](../butterflybuild/definitions.txt),
in dotted form (le0101 is `65003.1010`; a pod's spines share `65002.[pod]000`,
a plane's routers `65001.[plane]000`). In the eBGP-only sets each router peers with its
neighbors' link addresses and advertises its IPv6 loopback, with ECMP
across all equal paths. In the sets with shared ASes, routers in the same
AS don't learn each other's loopbacks (the paths carry their own AS);
leaves still reach every loopback.

Peering is IPv6 only, and IS-IS never carries IPv4. Every BGP set also
advertises each router's IPv4 loopback (/32) over its IPv6 sessions, as
IPv4 routes with IPv6 next hops (RFC 8950, `capability extended-nexthop`).
`--var ipv4_loopbacks=false` leaves the IPv4 loopbacks unrouted. When a
set advertises them, the check at the end of `routing apply` covers IPv4
loopbacks too.

### Stepping through the eBGP sets

The four `ebgp-*` sets are the same topology running four different eBGP
configurations, from "no hunt reduction" to "full hunt reduction." Because
build and routing are separate (see [usage.md](usage.md#workflow)), you can
build one lab once and step through all four, watching what each stage does
to convergence:

    butterflybuild build mylab --pods 4 && butterflybuild deploy mylab
    butterflybuild routing apply mylab ebgp-0-unique-as     # every router its own AS
    butterflybuild routing apply mylab ebgp-1-pod-spine-as  # + pod spines share an AS
    butterflybuild routing apply mylab ebgp-2-plane-as      # + plane routers share an AS
    butterflybuild routing apply mylab ebgp-3-leaf-filter   # + leaves advertise only their own

Applying a different set switches to it: it clears the previous routing
(pod by pod, planes last) and applies the new one, so each step shows that
set coming up on a clean fabric. Use `routing render mylab <set>` to diff a
set's configs without touching the lab, and `--var bmp=true` to watch BGP
state change as you go. `ebgp-0` is the slowest and most storm-prone
(above), so keep it to small labs.

## Unnumbered links

The programs don't depend on link addresses: `build` hands them to the
templates (`i.ipv6`, `i.peer_ipv6`), and the templates decide whether
to use them. To make a lab with unnumbered links (IPv6 link-local on
links, global addresses on the loopbacks only):

1. In `templates/leaf.conf.j2`, `spine.conf.j2` and `plane.conf.j2`,
   delete the `ipv6 address {{ i.ipv6 }}/{{ i.prefix_len }}` line from
   the link interfaces. Keep the `int lo` addresses.
2. `isis`, `isis-tuned` and `ebgp-overlay-spines` work as they are. IS-IS
   uses link-local addresses on links anyway, and the overlay peers
   between loopbacks.
3. The eBGP-only sets peer on link addresses. Copy one to a new folder
   in `routing/`. In its templates, change each `{{ i.peer_ipv6 }}` to
   `{{ i.name }}`, and make the `remote-as` line peer on the interface:

        neighbor {{ i.name }} interface remote-as {{ asn(i.peer) }}

   Then delete the `neighbor ... capability extended-nexthop` lines
   (and the `{% if %}` around them). FRR turns that capability on
   for interface neighbors by itself and doesn't show the line, so
   leaving it in makes every apply report it as a leftover.

   FRR then peers over link-local addresses, finding each neighbor with
   router advertisements, and carries the IPv4 loopbacks with IPv6 next
   hops (RFC 8950) as before.

`butterflybuild check` pings each link whose far end has no address on that
far end's link-local address, scoped to the near end's interface. A reply
proves the wiring, as the ping between configured addresses does
otherwise: `links: 8192 of 8192 answer (8192 over link-local: no address
configured)`. The interface count then covers only the loopbacks (`int
lo`, one per router): check compares addresses only for interfaces whose
`frr.conf` section gives one.

Tried on 2 pods: `check` passes, `isis` + `ebgp-overlay-spines` and an
interface-peering copy of `ebgp-3-leaf-filter` both reach every loopback
in IPv4 and IPv6, and applying again changes nothing.

## Workloads

Workloads are hosts attached to the leaves' workload ports (17-32). They
are optional: a lab without `workloads.yaml`, or with no rules in it (as
`butterflybuild new` writes it), has none. Workloads are part of the
containerlab topology, so changing them means `build` and `deploy` again.

### workloads.yaml

A list of rules. Each places `count` workloads of one kind on each leaf
it picks:

    - kind: linux              # a folder in workloads/
      leaves: all
    - kind: linux
      count: 2
      leaves: [pod2, le0101]
    - kind: linux
      attach: pair
      leaves: pod1

| Field    | Default  | Meaning |
|----------|----------|---------|
| `kind`   | required | the kind: a folder `workloads/<kind>/` |
| `count`  | `1`      | how many on each leaf picked (or each leaf pair) |
| `leaves` | `all`    | `all`, `podN`, `podN-M` or leaf names (`le0101`); one, or a list |
| `routes` | none     | a static route set for every workload the rule places: `routes/<name>.conf` (see [Static routes on workloads](#static-routes-on-workloads)) |
| `attach` | `single` | `single`: one link, to one leaf. `pair`: dual-homed, one link to each leaf of a pair (le01 + le02, le03 + le04, ... in a pod); a pair is used if either of its leaves is picked |

Placement and names:

- Rules are placed in file order. Each workload takes the next free
  workload port on its leaf (17, 18, ...); a pair takes the lowest port
  free on both leaves.
- Workloads are then numbered in each pod from 100, in leaf and port
  order (not rule order): `wk01100`, `wk01101`, ... The same file always
  gives the same names and addresses. Adding or removing a workload
  renumbers the workloads after it in the same pod.
- A rule asking for more ports than a leaf has left, or naming a pod or
  leaf the lab doesn't have, stops the build with an error naming the rule.

Addresses ([definitions.txt](../butterflybuild/definitions.txt) has the full rules):

| What | Example (wk01100 on le0101 port 17) |
|------|------|
| link, leaf end | `3fff:3:0101:17::0101/64` |
| link, workload end | `3fff:3:0101:17::1:100/64` |
| IPv4 loopback | `10.12.1.0/32` (number - 100; at most 256 per pod) |
| IPv6 loopback | `3fff:12:12:01:100::100/128` |

Workload links are IPv6 only. A workload's IPv4 address is the /32 on its
loopback, and IPv4 routes use IPv6 next hops in both directions.

### Workload kinds: workloads/<kind>/

Each kind is a folder holding `kind.yaml` and the files it binds into the
container:

    description: Plain Linux host; addresses and default routes set by setup.sh
    cmd: sleep infinity
    binds:
      setup.sh.j2: /etc/topobuild/setup.sh
    exec:
      - sh /etc/topobuild/setup.sh

| Field         | Default        | Meaning |
|---------------|----------------|---------|
| `description` | required       | one line saying what the kind is |
| `image`       | the lab's `image` | container image |
| `cmd`         | the image's own | command the container runs (containerlab `cmd`); `sleep infinity` keeps a container running without starting the image's program |
| `binds`       | none           | file in the kind's folder: path in the container. A file ending in `.j2` is a template, rendered for each workload into `build/workloads/<workload>/` (without `.j2`); other files are copied there as they are. Bound read-only |
| `exec`        | none           | commands run in the container once the lab is up (containerlab `exec`), in order |
| `bgp`         | `false`        | the workload runs BGP with its leaf: routing sets see `bgp` on the leaf's `workload_ports` entry and peer with it |
| `logs`        | none           | a folder in the container the workload writes output to, bound (writable) to `logs/workloads/<workload>/` in the lab folder; kept after `destroy`, moved to `logs/workloads.previous/` by the next `deploy` |

Templates in a kind see the workload's own variables: `name`
(`wk01100`), `role` (`workload`), `device_id` (`01100`), `group` and
`pod`, `number` (100-999), `loopback_v4`, `loopback_v6`, `kind`,
`interfaces` (its links: `eth01`, and `eth02` when dual-homed, with
`peer` = the leaf), `routes` (its route set's name, or none) and
`static_routes` (the route set's text, or an empty string), and the
topology variables (`pods`, `planes`, `spines_per_plane`, `ipv6_prefix`).

The baseline starter has three kinds:

| Kind     | What it is |
|----------|------------|
| `linux`  | a plain Linux host: the lab's image with FRR not started (`cmd: sleep infinity`); `setup.sh` adds the addresses and default routes to its leaf (IPv4 via the leaf's IPv6 link address) |
| `frr`    | FRR with its own `frr.conf`, `daemons` and `vtysh.conf`: addresses, static default routes to its leaf, its route set if its rule has one, and BGP with its leaf (`bgp: true`; see [Workloads and routing sets](#workloads-and-routing-sets)) |
| `exabgp` | ExaBGP on Ubuntu, BGP with its leaf; routes announced and withdrawn while the lab runs. Needs its image built first (see [Changing routes at runtime: ExaBGP](#changing-routes-at-runtime-exabgp)) |
| `bmp` | BMP collector (pmacct's pmbmpd); every router streams its BGP state to it when a BGP set's `bmp` knob is on. Needs its image built first (see [BMP collection](#bmp-collection)) |

(FRR's sharpd, a route generator, isn't in the FRR image, nor in Ubuntu's
or FRR's own packages: it needs FRR built from source. Static route sets
cover small, fixed sets of routes; ExaBGP covers routes that change.)

Containers with the management network on get a default route via
`eth0`; the starter kinds replace it (`linux`) or remove it (`frr`),
so traffic to the fabric goes through the leaf. The management subnet is
still reachable.

### Static routes on workloads

A rule's `routes: <name>` gives every workload it places the route set in
`routes/<name>.conf`: lines of FRR config, normally static routes written
by [routegen](routegen.md):

    routegen 10.100.0.0/24 --count 1000 > routes/customers.conf

    - kind: frr
      leaves: [le0101, le0201]
      routes: customers

The same set on several workloads advertises the same prefixes from each
(anycast). For different routes on each, either write a rule per leaf
with its own set, or make the set a template, `routes/<name>.conf.j2`,
rendered for each workload with its variables:

    ip route 10.200.{{ pod }}.{{ number - 100 }}/32 blackhole

The kind's templates place the text: the `frr` kind's `frr.conf.j2` puts
`{{ static_routes }}` after its default routes. If a kind's templates
never use `static_routes`, `build` warns that the routes go nowhere (the
`linux` kind, for one). The routes stay on the workload until a routing
set peers with the workload (see [Workloads and routing sets](#workloads-and-routing-sets)).

Tried on 2 pods: two workloads with 1000 IPv4 and 1000 IPv6 routes each
and one with a per-workload template; FRR loads them at start and `check`
passes.

### Workloads and routing sets

Routers boot with workload ports addressed and static routes to the
workloads' loopbacks (base leaf template), so each workload reaches its
own leaf. Reaching anything further needs a BGP routing set; the
baseline's BGP sets (`ebgp-0` to `ebgp-3`, `ebgp-overlay-spines`) do this
on leaves with workloads:

- advertise each workload's loopbacks (IPv4 /32, with `ipv4_loopbacks`,
  and IPv6 /128) and the leaf's workload block (`workload_prefix`, the
  /48 holding the workload links; the overlay advertises it on every
  leaf already). Hosts send IPv6 from their link address, inside that
  block, and IPv4 from their loopback;
- peer with each workload whose kind has `bgp: true`, on the workload
  port's link address, using the workload's AS number,
  65004.[device id] (`wk01100` is 65004.1100; definitions.txt);
- in `ebgp-3-leaf-filter` and the overlay, whose leaves advertise only
  routes they originate (`^$`), routes learned from workloads are tagged
  with community 65004:1 on the way in, and `local-only` lets that
  community out too.

`isis` alone carries no workload routes (IPv4 is never in IS-IS, and the
workload block is the overlay's job).

The `frr` kind's side of the session (in its `frr.conf.j2`, so up from
the start, waiting for the leaf): its own AS, `remote-as external` (the
leaf's AS depends on the routing set), advertising its loopbacks and its
route set (`redistribute static`, without its default routes), and
nothing it learned (`^$` out), so a host on two leaves is never transit.
It also ignores router advertisements (its `exec`): a leaf sends them on
a port with a BGP session using extended next hops (IPv4 over IPv6), and
the host would otherwise add an address of its own beside its planned
one, which `check` reports.

### Dual-homed workloads

A workload with `attach: pair` has a link to each leaf of a pair (le01 +
le02, ...), the same port on both, and an address on each link. Each
leaf addresses its own port, has its own static routes to the workload's
loopbacks, and (with a BGP routing set) advertises them, so the fabric
reaches the workload's loopback through both leaves (ECMP). How the
workload itself uses both links depends on its kind:

| Kind | Outbound | When a leaf's port goes down |
|------|----------|------------------------------|
| `linux`, `exabgp` | default routes with a next hop per link (ECMP, `setup.sh`) | the host skips the next hop whose link lost carrier (`ignore_routes_with_linkdown`); the leaf's static routes go, so it stops advertising the host |
| `frr` | BGP from both leaves (multipath), and static default routes via both | the BGP session on that link drops; the leaf stops advertising the host |
| `exabgp` (inbound) | | the host announces its routes to both leaves; the session on the down link drops |

Failure is noticed only when a port goes down (carrier, or a BGP session
dropping with it). A leaf that stops forwarding with its port still up
isn't noticed by a `linux` host at all, and by a BGP host only when its
hold timer runs out (BFD isn't configured): a "do it wrong" lab, or a
place to add BFD.

Tried on 2 pods with `ebgp-3-leaf-filter`, one dual-homed host of each
kind, pinging each host's loopbacks (IPv4 and IPv6) five times a second
from another pod while taking each of its leaves' ports down in turn: at
most one ping lost.

### Changing routes at runtime: ExaBGP

The `exabgp` kind runs [ExaBGP](https://github.com/Exa-Networks/exabgp)
(4.2, from Ubuntu's packages) with a BGP session to its leaf, for routes
that come and go while the lab runs: flaps, churn, a burst of prefixes.
Its image isn't pulled from anywhere: build it once, from the Dockerfile
in the kind's folder (Ubuntu 24.04 with ExaBGP, iproute2 and the usual
tools):

    docker build -t lab-exabgp:24.04 mylab/workloads/exabgp

then give it to some workloads:

    - kind: exabgp
      leaves: le0101
      routes: customers        # optional: announced from the start

and `build`, `deploy` and apply a BGP routing set. Once the session is
up, drive it with `exabgpcli` in the container:

    docker exec clab-mylab-wk01100 exabgpcli announce route 10.101.0.0/24 next-hop self
    docker exec clab-mylab-wk01100 exabgpcli withdraw route 10.101.0.0/24 next-hop self
    docker exec clab-mylab-wk01100 exabgpcli show adj-rib out

Many prefixes in one command (2000 take about half a second):

    docker exec clab-mylab-wk01100 exabgpcli announce attributes next-hop self nlri 10.102.0.0/24 10.102.1.0/24 ...

One family per command: with `next-hop self`, ExaBGP takes the family
from the next hop, so IPv4 and IPv6 prefixes mixed in one `attributes`
command are announced wrongly (the IPv4 ones never reach the leaf).

Routes announced this way are gone when the container restarts; the
loopbacks and the route set are announced again. How it is set up:

- `start.sh` (the container's command) creates the named pipes
  `exabgpcli` uses, owned by the `exabgp` user ExaBGP runs as, and runs
  ExaBGP; it retries its session until the links and the leaf's BGP are
  there;
- `setup.sh` adds addresses and routes, as for `linux` hosts, and makes
  the host ignore router advertisements (see the `frr` kind);
- `exabgp.conf` has one neighbor per link (the leaf), AS numbers in plain
  form (ExaBGP doesn't read dotted ones: 65004.1100 is 4260103244), the
  leaf's AS as every baseline BGP routing set numbers leaves
  (65003.[device id]0), extended next hops so IPv4 routes have IPv6 next
  hops, and as routes the loopbacks and the route set (each `ip route` /
  `ipv6 route` line's prefix; the next hop is the workload).

Tried on 2 pods with `ebgp-3-leaf-filter`: the session comes up, the
route set and routes announced at runtime reach the plane routers and go
when withdrawn, and `check` and host-to-host pings pass.

### Replaying real routes (MRT dumps)

For real AS paths and communities instead of generated prefixes, replay a
routing table dump through an `exabgp` workload. Nothing in topobuild is
needed beyond the `exabgp` kind; the conversion is done by `mrt2exabgp.py`
from [mrtparse](https://github.com/t2mune/mrtparse).

**1. Get a dump.** RIPE RIS and RouteViews publish MRT dumps of their
collectors' tables. RIS's are at
`https://data.ris.ripe.net/rrcNN/latest-bview.gz`; the smaller collectors
are the easiest start (rrc26 was 36 MB: 1.1 million IPv4 and 266,000 IPv6
prefixes).

**2. Get the converter.** `mrt2exabgp.py` is one of mrtparse's examples,
which the pip package leaves out, so take it from the repository:

    pip install mrtparse
    git clone --depth 1 https://github.com/t2mune/mrtparse.git

**3. Convert, one family at a time.**

    python3 mrtparse/examples/mrt2exabgp.py -4 self -G 50000 latest-bview.gz > v4.txt
    python3 mrtparse/examples/mrt2exabgp.py -6 self -G 50000 latest-bview.gz > v6.txt

- `-4 self` / `-6 self`: that family only, with the workload itself as the
  next hop. Converting both at once puts IPv4 and IPv6 prefixes with the
  same attributes in one command, which ExaBGP announces wrongly (see
  above).
- `-G 50000`: one command per set of identical attributes (within each
  50,000 prefixes) instead of one per prefix. ExaBGP takes about 100-150
  commands a second whatever their size, so this is what makes large
  replays practical: a full IPv4 table is about 150,000 commands grouped,
  1.1 million not.
- It takes the first collector peer's entry for each prefix (`-a` for
  every peer's).
- It doesn't exit when it is done (it is written to run as an ExaBGP
  process): stop it once the file stops growing. rrc26 took about a minute.

**4. Put the workload's AS first.** Each line carries the collector's AS
path as it was. FRR drops eBGP routes whose path doesn't start with the
peer's own AS (`enforce-first-as`), silently: they don't even show in
`received-routes`. The workload's AS is `local-as` in its
`build/workloads/<name>/exabgp.conf`:

    grep -m1 local-as mylab/build/workloads/wk01100/exabgp.conf
    sed -i 's/as-path \[/as-path [4260103244 /' v4.txt v6.txt

**5. Start small.** Every router in the lab carries every route: 1.4
million routes on each of 80 routers is a lot of memory. Each line is one
group of prefixes, so take part of the file to begin with:

    head -n 1000 v4.txt > v4-part.txt

**6. Feed it** into the pipe `exabgpcli` uses; the command returns once
ExaBGP has read everything:

    docker exec -i clab-mylab-wk01100 sh -c 'cat > /run/exabgp/exabgp.in' < v4-part.txt

**7. Take it away again** with the same lines turned into withdrawals:

    sed 's/^announce/withdraw/' v4-part.txt | docker exec -i clab-mylab-wk01100 sh -c 'cat > /run/exabgp/exabgp.in'

Tried on 2 pods with `ebgp-3-leaf-filter`, from rrc26: 50,000 IPv4 routes
(8,110 commands) in 76 s, 20,000 IPv6 routes (14,095 commands: IPv6
attributes group less well) in 2 minutes, all on the plane routers with
their AS paths and communities (plus the leaf's 65004:1); withdrawing the
50,000 took 76 s. A full table wasn't tried: by the same rate, 30-40
minutes.

Not tried: replaying update files (`updates.*.gz`, churn rather than a
table). `mrt2exabgp.py` paces them as recorded, but writes `withdrawn`
where ExaBGP expects `withdraw`, mixes every collector peer's updates into
one stream, and its `-s` (one peer only) never matches anything. Expect
to fix those in a copy of the script.

### BMP collection

BMP (BGP Monitoring Protocol, RFC 7854) has each router stream its BGP
state to a collector: every session coming up or down, and every route
each peer sends it (before or after its inbound policy) or that it
picks as best. Every BGP routing set in the baseline starter can turn it
on, and the `bmp` kind is the collector.

**1. Build the collector's image** (pmacct's pmbmpd image plus `ip`,
which the workload setup needs):

    docker build -t lab-bmp:1.8.0 mylab/workloads/bmp

**2. Add a collector** in `workloads.yaml`. It is a host on a leaf like
any other, and every router reaches it through the fabric, so the lab
needs no management network for it:

    - kind: bmp
      leaves: le0101

`build` and `deploy` as usual.

**3. Apply a BGP set with the `bmp` knob on:**

    butterflybuild routing apply mylab ebgp-3-leaf-filter --var bmp=true

Every router (leaves, spines, plane routers) connects to each `bmp`
workload's IPv6 loopback, port 1790, from its own loopback
(`source-interface lo`: link addresses aren't routed everywhere). The
sessions come up once the set routes the collector's loopback, and each
router then sends everything it has, so starting BMP late misses
nothing but the history.

Turning BMP on or off on a lab already running the set changes only the
BMP lines, in one step (see usage.md, `routing apply`). Tried on 2 pods:
on and off with no BGP session changing.

**4. Read the output** in `logs/workloads/<collector>/` in the lab
folder: one file of JSON lines per router, named after its loopback
(`bmp-3fff_10_10_101__101.json` is le0101), plus pmbmpd's own log:

    grep -h '"peer_up"' mylab/logs/workloads/wk01100/bmp-*.json | wc -l
    tail -f mylab/logs/workloads/wk01100/bmp-3fff_11_11_101__101.json

What gets sent is the `bmp_monitor` knob, a list of `pre-policy` (routes
as received), `post-policy` (after inbound policy) and `loc-rib` (the
router's best paths):

    --var bmp=true --var 'bmp_monitor=[pre-policy, loc-rib]'

How it is set up:

- the baseline `daemons` file starts bgpd with `-M bmp` (the module is in
  the FRR image; it does nothing until configured);
- each BGP set's templates add, inside their own `router bgp`, a `bmp
  targets` block per `bmp` workload when the knob is on. Routing
  templates see the lab's workloads as `workloads` (as in routers.json),
  which is how they find the collectors. The block is in every set rather
  than a set of its own because `router bgp` needs the AS number, which
  each set numbers its own way;
- `pmbmpd.conf` in the kind's folder: the port, room for 2000 routers,
  one JSON file per router, files readable by all (pmacct makes them
  root-only otherwise). Periodic table dumps are there, commented out;
- the kind's `logs: /var/log/pmacct` binds the output folder.

pmbmpd accepts one pending connection at a time (its listen backlog is
1), so when every router connects at once most attempts are dropped and
retried by the kernel, with growing waits. On 2 pods all 80 sessions were
up within about 2 minutes of the set first coming up, and within 20
seconds when turned on in a converged lab; larger labs take longer.

Several `bmp` workloads: every router connects to each. BMP to a
collector on the host instead (through the management network) is
possible too, with your own `bmp connect` in the templates, but the
management network doesn't exist in labs too large for it.

### Using Ubuntu (or another image) for linux hosts

The `linux` kind only needs a shell and iproute2's `ip` (busybox's `ip`
can't add an IPv4 route with an IPv6 next hop). To run Ubuntu instead,
build an image with the tools you want:

    FROM ubuntu:24.04
    ENV DEBIAN_FRONTEND=noninteractive
    RUN apt-get update \
     && apt-get install -y --no-install-recommends \
          iproute2 iputils-ping traceroute iperf3 tcpdump \
     && rm -rf /var/lib/apt/lists/*

    docker build -t lab-host:24.04 .

then set it in `workloads/linux/kind.yaml` (the line is there, commented
out):

    image: lab-host:24.04

and `build` and `deploy` again. The stock `ubuntu` image won't do: it has
no `ip`, `ping` or `traceroute`. Tried on 2 pods: setup runs and the hosts
reach their leaves over IPv4 and IPv6.

### The leaf side: workload_ports

Leaf templates see each port with a workload attached in
`workload_ports`. Each entry has every field of an `interfaces` entry
(`name`, `port`, `ipv6`, `prefix_len`, `peer`, `peer_port`,
`peer_interface`, `peer_ipv6`), with `peer` being the workload, plus
`kind` and `bgp` (the kind's `bgp`). They are kept out of `interfaces` so routing sets don't run on
them unless written to. The baseline leaf template addresses each port
and adds static routes to the workload's loopbacks:

    {% for p in workload_ports %}
    interface {{ p.name }}
     description to {{ p.peer.name }} ({{ p.kind }})
     ipv6 address {{ p.ipv6 }}/{{ p.prefix_len }}
    exit
    !
    {% endfor %}
    ...
    {% for p in workload_ports %}
    ip route {{ p.peer.loopback_v4 }}/32 {{ p.peer_ipv6 }} {{ p.name }}
    ipv6 route {{ p.peer.loopback_v6 }}/128 {{ p.peer_ipv6 }} {{ p.name }}
    {% endfor %}

The static routes name the interface. Without it, when the port goes
down the next hop resolves through any covering route instead (the BGP
sets' blackhole for the workload block), the route stays up, and the leaf
goes on advertising a workload it can't reach: traffic for a dual-homed
host is dropped at that leaf. (A lab that leaves the interface out shows
exactly that.)
