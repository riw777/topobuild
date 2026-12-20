# Using topobuild

What goes inside a lab folder (settings, templates, variables) is described
in [lab-format.md](lab-format.md). This guide covers the commands.

`railbuild` (rail-only, rail-optimized and multi-plane AI fabrics) has
the same commands and works the same way; where this guide says
`butterflybuild`, use `railbuild` for a rail lab. Its size is set in
lab.yaml (no `--pods`), it has no workloads, and its parts for `--only`
are `fabric` and `group`: see [railbuild.md](railbuild.md).
`dragonflybuild` (dragonflies) is the same, with `group` as its only
part: see [dragonflybuild.md](dragonflybuild.md).

## Workflow

    butterflybuild new bad-as                 # 1. create a lab from a starter
    # 2. edit bad-as/lab.yaml (size, addresses) and bad-as/templates/*,
    #    and bad-as/workloads.yaml to attach hosts to the leaves
    butterflybuild build bad-as               # 3. generate configs and topology into bad-as/build/
    butterflybuild deploy bad-as              # 4. host check, deploy, link check
    butterflybuild check bad-as               #    check again at any time
    butterflybuild routing apply bad-as isis  # 5. add routing from the routing set "isis"
    butterflybuild destroy bad-as             # 6. tear it down

Routers boot with only their interfaces and loopbacks configured. Routing
is added in step 5 from a *routing set*: a folder in the lab's `routing/`
folder (here `bad-as/routing/isis/`) holding a `set.yaml` and a template
for each kind of router (leaf, spine, plane) that writes that routing
configuration. `butterflybuild routing list bad-as` shows the lab's sets; the
starters include `isis` and several eBGP sets, and you can copy one and
change it to make your own. Apply a set at any time; applying another one
switches to it (clearing the old one first), and `butterflybuild routing clear`
takes routing off again. See [lab-format.md](lab-format.md#routing) for what goes
in a set.

Build and routing are separate phases, not one step: `build` and `deploy`
make only the topology and each router's base config, once; a routing set
is rendered and applied afterwards, on the running lab. You can apply,
switch and clear routing sets as many times as you like without rebuilding
or redeploying, so one lab is a good way to compare how different routing
comes up: build it once, then apply a set at a time and watch each one
(the [butterflybuild.md](butterflybuild.md#stepping-through-the-ebgp-sets)
guide shows the starter's eBGP sets stepped through on one lab).

To change a deployed lab's base configuration, destroy it, edit, build and
deploy again.

Labs live wherever you like, outside this repository. A lab is one folder
and can be moved, copied or shared as a unit.

## Commands

### `butterflybuild new <lab> [--from <starter>]`

Creates the folder `<lab>` with a `lab.yaml` holding default settings and a
`templates/` folder copied from a starter (default: `baseline`). A name
without a path is created in the current directory; missing parent folders
are created. `new` refuses a folder that already exists, so it never
overwrites a lab.

The folder name is the lab name, and also the containerlab lab name. It may
contain only letters, digits, `-` and `_`. Keep it short: every container is
named `clab-<lab>-<router>`.

### `butterflybuild starters`

Lists the starters that `new --from` accepts.

### `butterflybuild build <lab> [--pods N] [--image IMAGE]`

Renders every router's config from the lab's templates, and each
workload's files from its kind (if the lab's `workloads.yaml` has rules,
see [butterflybuild.md](butterflybuild.md#workloads)), and writes the
containerlab topology, all into `<lab>/build/`. Settings come from
`lab.yaml`; `--pods` and `--image` override them for this build only
(`lab.yaml` is not changed).

Nothing is written unless every router's template renders, so a template
error leaves the previous build as it was. Errors name the template, the
router and the line.

`build` refuses to run while the lab is deployed, because it would replace
files the running routers have mounted. Run `butterflybuild destroy` first.

`build` warns if the host's neighbor table is too small for the lab (see
[Host setup](#host-setup)). It never needs root and never changes the host.

### `butterflybuild deploy <lab> [--no-check] [-- containerlab options]`

1. Checks the lab has been built.
2. Checks the host's IPv6 neighbor table limits against the lab's size. If
   they are too small, it stops and prints the fix (see
   [Host setup](#host-setup)).
3. Moves the last run's router logs from `logs/frr/` to
   `logs/frr.previous/`, and workload output (a BMP collector's, say)
   from `logs/workloads/` to `logs/workloads.previous/`, replacing the
   ones before, unless the lab is running; see [Router logs](#router-logs).
4. Runs `containerlab deploy` on `build/topology.clab.yaml`.
5. Runs the same checks as `butterflybuild check`, retrying for up to 30 seconds
   while FRR applies its configuration. `--no-check` skips this.

Anything after `--` is passed to containerlab unchanged, for example
`butterflybuild deploy bad-as -- --reconfigure`.

Deploying needs root or membership of containerlab's `clab_admins` group,
as containerlab itself does. Under sudo, give the full path, because sudo
doesn't search `~/.cargo/bin`:

    sudo "$(command -v butterflybuild)" deploy bad-as

Running `containerlab deploy -t <lab>/build/topology.clab.yaml` yourself
also works, if the host is already set up; you just don't get the checks.

### `butterflybuild check <lab>`

Checks a deployed lab against its build:

- every interface given an IPv6 address in its `frr.conf`, the loopback
  (`int lo`) included, is up and has exactly that address;
- every link answers: one end pings the other end's configured address.
  Every link has its own /64, so with no routing a reply proves the wiring.
  If the other end has no address configured (unnumbered links), it pings
  that end's link-local address instead, scoped to its own interface.
- each workload has the addresses planned for it in `routers.json` (each
  link's address and its IPv6 loopback), and its leaf can ping it. Kinds
  set addresses their own way (a script, an frr.conf), so the plan is
  what they are checked against; a reply also shows the kind's setup ran.

A ping that gets no answer is tried once more before it counts as a
problem (a first packet can be lost while the neighbor is looked up).

It prints a summary and up to 20 problems, and exits with an error if there
are any. A lab that changes addressing on purpose will show those changes
as problems.

### `butterflybuild destroy <lab> [-- containerlab options]`

Runs `containerlab destroy`. containerlab leaves its `clab-<lab>/` folder
in `build/` afterwards; `butterflybuild destroy <lab> -- --cleanup` removes it
too.

### `butterflybuild routing list <lab>`

Lists the lab's routing sets (folders in `routing/`) with their
descriptions. See [lab-format.md](lab-format.md#routing).

### `butterflybuild routing render <lab> <set>... [--var KNOB=VALUE ...] [--stack]`

Writes each router's full config (its base config, then each set's
routing part, in the order given) to `build/routing/<router>.conf`. It
doesn't touch the routers: use it to read or diff what applying the sets
would do. With `--stack`, the sets go on top of the stack the routers
run (see [Applying sets in stages](#applying-sets-in-stages)). The lab
must have been built; it needn't be deployed.

    butterflybuild routing render mylab isis
    butterflybuild routing render mylab isis --var advertise_passive_only=false
    butterflybuild routing render mylab isis ebgp-overlay-spines     # stacked

### `butterflybuild routing plan <lab> [--batches plan|all] [--only PARTS] [--no-uplinks]`

Lists the steps `routing apply` takes with the same options, and which
routers and links each one gives routing to; touches nothing:

    $ butterflybuild routing plan mylab --only planes,pod2 --no-uplinks
    2 steps for mylab (80 routers):
        1. planes: 16 plane (all links)
        2. pod 2 inside: 16 leaf (all links), 16 spine (inside links)
    routers not listed keep the routing they have

### `butterflybuild routing apply <lab> <set>... [options]`

Renders as `routing render` does (and writes `build/routing/` too), then
puts each router's full config on it with FRR's `frr-reload.py`, which
changes only what differs, 32 routers at a time. The lab must be deployed.

    butterflybuild routing apply mylab isis
    butterflybuild routing apply mylab ebgp-3-leaf-filter     # switch: IS-IS is cleared first

| Option | |
|---|---|
| `--var KNOB=VALUE` | override a knob from the sets' `set.yaml` (repeatable) |
| `--batches plan\|all` | in steps (default) or every router at once; `plan` given explicitly also steps routers that already run the sets (see below) |
| `--only PARTS` | only some of the lab: `planes`, `pod` (every pod), `podN`, `podN-M`, comma-separated (see [Applying part of the lab](#applying-part-of-the-lab)) |
| `--no-uplinks` | leave out the pods' uplinks: pods don't join the fabric |
| `--step` | ask before each step |
| `--quiet SECONDS` | how long nothing may change before a step counts as settled (default: the sets' `quiet`, else 15) |
| `--settle-timeout SECONDS` | stop if a step hasn't settled by then (default 600) |
| `--no-wait` | don't wait between steps (and skip the final check) |
| `--in-place` | switch from other sets without clearing them first (see [Switching to another set](#switching-to-another-set)) |
| `--stack` | put the sets on top of what the routers already run, without clearing (see [Applying sets in stages](#applying-sets-in-stages)) |
| `--no-check` | skip the final check that every leaf reaches every loopback |

`butterflybuild routing plan <lab>` lists the steps (it takes `--batches`,
`--only` and `--no-uplinks` too) without touching anything.

By default (`--batches plan`) it works in steps, so each part of the
fabric comes up on its own before it joins the rest:

1. the plane routers (32 per step); nothing forms yet;
2. for each pod in turn:
   - **inside**: its leaves, and its spines' links to the leaves; the pod
     converges on its own;
   - **uplinks**: its spines' links to the planes; the pod joins the
     fabric.

On a 2-pod lab that is 5 steps; on 32 pods, 8 + 64. When it's done every
router has the same config as with `--batches all` (every router at
once). Steps rely on the set's templates using `active` (see
[lab-format.md](lab-format.md#active-links)).

Before the steps, it asks every router (`frr-reload.py --test`, which
changes nothing) whether it already has its config, and leaves those out.
So applying the set that is already there does nothing, and running again
after a failed apply picks up where it stopped. (With an explicit
`--batches`, every router is applied to; frr-reload.py then finds nothing
to change on the ones that have their config.)

Routers that already run the same sets (by `build/applied.json`) and
only need a change, because a knob or a template changed, get it in one
step of their own, first, with all their links: stepping them would take
routing off their links and put it back, resetting sessions for nothing.
So do routers that already run part of the sets being applied
(`--stack`), or that have the new sets on top of what is being applied:
their links are left in place and only the diff is reloaded.

    80 routers already run ebgp-3-leaf-filter: changing them in one step (--batches plan steps them)
    80 routers run a part of isis: changing them in one step (--batches plan steps them)

Any others (routers with no routing yet, or cleared) still come up in
steps after that. `--batches plan` given explicitly steps every router,
as before. Tried on 2 pods: turning BMP on with `--var bmp=true` changed
the 80 routers in one step (320 lines) with no BGP session going down;
with pod 2 cleared, pod 1 and the planes changed in one step and pod 2
came up in its two steps.

#### Switching to another set

Applying a different set first clears the routers' old routing, as
[`routing clear`](#butterflybuild-routing-clear-lab-options) does (one pod at a
time, the plane routers last), then brings the new set up in steps. It
knows what each router runs from `build/applied.json`, which `apply` and
`clear` keep (and `build`, `deploy` and `destroy` reset).

Why not switch in place: at scale, taking routing off the plane routers
first drops every pod's uplinks at once. Switching 16 pods from
`ebgp-0-unique-as` to `isis` in place set off a fabric-wide path-hunting
storm: the whole 32-CPU host for 20 minutes, and reloads that didn't take.
Clearing a pod at a time withdraws only that pod's routes from the rest.

`--in-place` switches without clearing (whatever the new configs don't
have is removed as each router is reached). It suits small changes, such
as `ebgp-2-plane-as` to `ebgp-3-leaf-filter`, which only adds a filter on
the leaves. Changing only `--var` knobs of the same sets is always done in
place.

#### Applying sets in stages

`--stack` puts the given sets on top of what each router already runs
(from `build/applied.json`) instead of replacing it: the recorded sets
come first, the new ones after, and `frr-reload.py` adds only the
difference. Nothing is taken off the links, so sessions stay up and the
step settles as fast as a knob change. It is the in-place switch the
other way round: where `--in-place` swaps a set, `--stack` grows the
stack.

    butterflybuild routing apply mylab isis
    butterflybuild routing apply mylab ebgp-overlay-spines --stack
    butterflybuild routing render mylab isis --stack    # same stack, on paper

The `--var` knobs recorded with the first apply are kept (a `--var` for
the same knob overrides the recorded value), and `build/applied.json`
then records the whole stack. The lab's routers need to run one uniform
stack: a lab applied partly with `--only` has two, so name the part
(`--only`). A set the router already runs is a no-op on it. To shrink
the stack, `routing clear` and reapply what should remain.

#### Waiting for each step to settle

After each step (and after the only one, with `--batches all`) it waits
until the lab has settled before going on. It only uses signals that work
the same for every routing protocol:

- **lab CPU**: the routers' CPU use, read from the host's cgroup files
  every second (cheap: no `docker exec`). It must stay under the idle lab
  (measured for 3 s before the first step) times 1.5, plus half a CPU;
- **route counts**: `show ipv6 route summary json` (routes per type, in
  the RIB and the FIB) from at most 16 routers every 5 s: the lab's first
  and last leaf and plane router, and routers from the step. They must
  not change.

Both must hold for `quiet` seconds. Protocol timers can leave quiet gaps
while routing is still converging, so `quiet` must be longer than the
longest one: the starter `isis` set's `set.yaml` asks for 40 s, because
leaf and spine routers keep FRR's 30 s LSP generation interval; with 15 s
a step can look settled before the first LSPs go out. Stacked sets use
the longest `quiet` among them, and `--quiet` overrides it.

It stops, leaving the routing applied so far in place, if a step hasn't
settled within `--settle-timeout`, or if less than 15% of the host's
memory is available. Running the same command again continues from there.

Sampling costs about 45 ms of host CPU per router asked: around 3-4
CPU-s per step, whatever the lab's size. Each step's line shows it next to
the lab's own CPU use.

#### Applying part of the lab

`--only` keeps the steps for the parts named, and `--no-uplinks` drops
the uplinks steps:

    butterflybuild routing plan mylab --only planes,pod1-2       # see what it would do
    butterflybuild routing apply mylab isis --only pod1-2 --no-uplinks

Routers outside the parts keep the routing they have, so a lab can run one
set in some pods and another elsewhere, or have pods that never join the
fabric. Some picks form nothing by themselves: a pod's uplinks need the
plane routers to have the same routing. Applying the whole set later fills
in only what's missing. The final reachability check runs only when the
whole lab was applied.

#### Going step by step, and stopping

With `--step` it shows each step and asks before running it: Enter runs
it, `a` runs it and the rest without asking again, `q` stops.

Ctrl-C stops after the step in progress (at once, if it is waiting for the
step to settle or for an answer). The routers that step was changing are
finished first: `docker exec` runs in its own process group, so Ctrl-C
doesn't reach a router halfway through its reload. A second Ctrl-C quits
at once and may leave that step half done.

Stopping, a timeout or failed routers all leave the routing applied so
far on the routers. Running the same command again carries on from there:
routers that already have their config are left out.

#### The apply log

Each step of `apply` or `clear` adds a row to `logs/routing-apply.csv` in the lab folder, as
soon as the step ends, so stopped runs are recorded too. The file is kept
across builds, so it collects data to compare sets, knobs and lab sizes:

| Column | |
|---|---|
| `run` | when the command started (UTC); the same for every step of a run |
| `sets`, `vars`, `batches`, `only` | what was applied, and how (`only` includes `no-uplinks`); `sets` is `clear` for `routing clear` |
| `step`, `name`, `routers` | the step; steps clearing old routing before an apply are named `clear ...` |
| `lines_added`, `lines_removed`, `failed` | what the reloads changed; routers that failed |
| `apply_s` | seconds to put the configs on the routers |
| `settled`, `settle_s` | `yes` or `no` (stopped, timed out, memory low), and seconds waited; `-` with `--no-wait` |
| `lab_cpu_s` | CPU seconds the lab's routers used from the start of the apply to the end of the wait |
| `peak_cpus` | most CPUs the lab used in one second while waiting |
| `sample_execs` | route count samples taken (about 45 ms of host CPU each) |
| `quiet_s` | the `quiet` the run used |

#### Checking reachability

When the whole lab has been applied and has settled, it asks every leaf
for its route table and checks that it has a route to every other
router's IPv6 loopback. Leaves are never in a shared AS in the starter
sets, so they should reach every loopback; spines and plane routers in a
shared AS can't learn each other's loopbacks over eBGP, which is why only
leaves are checked. It is a report, not an error: missing routes may be
the point of the lab. `--no-check` skips it (one `docker exec` per leaf).

#### Output

It prints a line per step (and how it settled), then how many lines were
added and removed over all steps, and:

- routers where the apply failed (config rejected, or the router's config
  still differs afterwards); it stops after that step and exits with an
  error;
- lines that still differ after the reload: written differently from how
  FRR shows them, so every apply changes them again (see
  [lab-format.md](lab-format.md#write-routing-config-the-way-frr-shows-it));
- a note when `frr-reload.py` complained but the config matches anyway.
  Removing a section makes it try to remove lines that went with the
  section, and those fail; nothing is wrong.

With `--no-wait`, `apply` returns once the configs are on the routers,
not when routing has converged. On a 2-pod lab, the starter `isis` set
takes about 40 s to converge: leaf and spine routers keep FRR's default
LSP generation interval, and only the plane routers are tuned (a lesson in
itself).

Routing changes are runtime only: a router that restarts comes back with
its base config. Apply the set again to restore it.

### `butterflybuild routing clear <lab> [options]`

Takes routing off the routers: each gets its base config back (interfaces
and loopbacks only). In the bring-up order reversed: one pod at a time,
from the last (leaves and spines together; the pod's routes are withdrawn
from the rest of the fabric once), then the plane routers, 32 per step.
Waits for each step to settle, as `apply` does.

    butterflybuild routing clear mylab
    butterflybuild routing clear mylab --only pod3-4     # just these pods

It takes `apply`'s options for choosing and pacing steps (`--only`,
`--batches`, `--step`, `--quiet`, `--settle-timeout`, `--no-wait`; not
`--no-uplinks`). Routers already at their base config are left alone. The
quiet time comes from the sets the routers ran (from `build/applied.json`).

## Host setup

The kernel's IPv6 neighbor table is shared by every container on the host,
and its default limit (1024 entries) is too small even for a 2-pod lab,
which needs about 4,200. A 32-pod lab needs about 67,000. When the table
fills, links fail with `sendto: Invalid argument` and the kernel logs
`neighbor table overflow!`.

To raise them until the next reboot:

    sudo sysctl -w net.ipv6.neigh.default.gc_thresh1=32768 \
                   net.ipv6.neigh.default.gc_thresh2=65536 \
                   net.ipv6.neigh.default.gc_thresh3=131072

To keep them across reboots:

    printf '%s\n' 'net.ipv6.neigh.default.gc_thresh1 = 32768' \
                  'net.ipv6.neigh.default.gc_thresh2 = 65536' \
                  'net.ipv6.neigh.default.gc_thresh3 = 131072' \
        | sudo tee /etc/sysctl.d/90-topobuild.conf

These values cover the largest lab (32 pods) with room to spare, or
several smaller labs at once.

## Working on a router

Routers are containers named `clab-<lab>-<router>`. Use `docker exec`;
there is no SSH server in the FRR image, and the management network isn't
needed:

    docker exec -it clab-mylab-le0302 vtysh    # FRR command line
    docker exec -it clab-mylab-le0302 sh       # shell, if the image has one

To run the same command on many routers at once (and keep each one's
output), use [labexec](labexec.md):

    labexec mylab label:pod=2 -c 'show bgp summary'

`check` needs `sh`, `ip` and `ping` in the image (the default FRR image
has them).

Changes made in vtysh last until the router restarts. `write memory`
fails with "Read-only file system": the router's `frr.conf` is its base
config in `build/configs/`, mounted read-only so it stays as built. To
change the base config for good, edit the lab's templates and rebuild.

## Router logs

Each router's FRR daemons log to `logs/frr/<router>/frr.log` in the lab
folder, with millisecond timestamps:

    tail -f mylab/logs/frr/le0101/frr.log
    grep -h ADJCHANGE mylab/logs/frr/*/frr.log | sort    # every router, in time order

The folder is bound into the router at `/var/log/frr`; the base
templates set what is logged:

    log file /var/log/frr/frr.log informational
    log timestamp precision 3

Change the level there, or drop the lines to log nothing. Debugs (`debug
bgp updates` in vtysh) go to the same file. There is no rotation: a debug
left on across a large lab fills the disk quickly.

- `build` creates the folders and empty `frr.log` files; `deploy` moves
  the last run's to `logs/frr.previous/` first, so each run starts empty.
  `destroy` leaves them.
- FRR runs as its own user in the container and would make its log file
  readable only by that user. Because topobuild creates `frr.log` first
  (yours, writable by anyone), FRR appends to it and you can read it. A
  file under another name, from your own `log file` line, is FRR's:
  read it with `docker exec` or sudo.
- `routing apply` adds `frr-reload.log` (frr-reload.py's own log, owned by
  root, readable by all).
- Workloads whose kind names a `logs:` folder (the `bmp` collector) write
  to `logs/workloads/<workload>/` the same way (see
  [butterflybuild.md](butterflybuild.md#bmp-collection)).

## Running several labs at once

Router addresses never clash between labs, because each router has its own
network namespace. The management networks do share the host, so labs
deployed at the same time need different `mgmt_ipv4` subnets and different
`ipv6_prefix` blocks in their `lab.yaml` (for example `3fff::/24` with
`10.99.0.0/16`, and `3fff:100::/24` with `10.98.0.0/16`). See
[lab-format.md](lab-format.md#settings-labyaml).

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `check` reports links with no answer; kernel log says `neighbor table overflow!` | Neighbor table limits too small: see [Host setup](#host-setup). |
| `lab ... is deployed (N containers); destroy it before rebuilding` | Run `butterflybuild destroy <lab>`, then build again. |
| `... has not been built yet` | Run `butterflybuild build <lab>` before `deploy`, `check` or `destroy`. |
| `undefined value: ... is undefined (in leaf.conf.j2:7)` | A template uses a variable that doesn't exist; see the variable list in [lab-format.md](lab-format.md#template-variables). |
| `containerlab deploy` fails with a network or subnet error | Another deployed lab (or Docker network) uses the same management subnet; give this lab a different `mgmt_ipv4` and `ipv6_prefix`. |
| `containerlab deploy` fails part way with `container network namespace is not available` (Docker log: `exchange full`) | More than 1023 containers (routers and workloads) on the management network; set `management: false` in `lab.yaml` and build again. `build` warns about this. |
| `destroy` hardly moves, `docker ps` doesn't answer, load average in the thousands | The routers are in a routing storm (e.g. path hunting in `ebgp-0-unique-as` at scale) and starve Docker itself. Kill the routers' processes through the kernel instead of Docker, then let `destroy` finish: `sudo sh -c 'for d in /sys/fs/cgroup/system.slice/docker-*.scope; do echo 1 > $d/cgroup.kill; done'` (this kills **every** Docker container on the host; with other containers running, pick the lab's from `docker ps --no-trunc -q --filter label=containerlab=<lab>` while Docker still answers). Containers that turned zombie may be left: `docker rm -f` them, and remove leftover `clab-*` veth interfaces with `sudo ip link del`. |
| IS-IS adjacencies flap, or a large lab won't converge, after `routing apply ... isis` | Busy routers can miss hellos and drop adjacencies, which sets off more work. Try a longer hold time: `butterflybuild routing apply <lab> isis --var hello_multiplier=20` (60 s instead of FRR's 9 s). |
| `sudo: butterflybuild: command not found` | Use `sudo "$(command -v butterflybuild)" ...`. |
