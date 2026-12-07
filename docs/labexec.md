# labexec

`labexec` runs one command in many containers of a running containerlab
lab at the same time, and keeps each container's output in a folder. It
is installed with routegen (`cargo install --path core` puts it in
`~/.cargo/bin`) but works on any containerlab lab, not only topobuild's.

    labexec mylab label:role=leaf -c 'show bgp summary json' -n before

    ran vtysh -c 'show bgp summary json' on 32 nodes in 0.1 s: 32 ok, 0 failed; output in labexec/mylab/20261206T215056Z-before

Uses: snapshots of state before and after an event (counters, timers,
tables), turning debugs on or off across a part of the lab, and
failure injection.

## Finding the lab

containerlab writes `clab-<lab>/topology-data.json` when it deploys a
lab: every node with its container name, group, kind, image and labels.
`labexec` reads it, so the first argument is any of:

- that file;
- the `clab-<lab>/` folder;
- the folder holding `clab-<lab>/` (where the topology file is);
- a topobuild lab folder (it looks in `build/clab-<lab>/`).

The lab has to be deployed (the file is written on deploy).

## Picking nodes

Terms after the lab say which nodes to run on. A node matching any term
is picked; a term starting with `!` leaves its nodes out (quote it in the
shell). Terms can also be comma-separated in one argument.

| Term | Picks |
|---|---|
| `all` | every node |
| `le0101`, `le01*`, `sp0?33` | nodes by name (or container name); `*` and `?` are wildcards |
| `group:spine` | nodes in a containerlab group |
| `kind:linux` | nodes of a containerlab kind |
| `label:pod=2`, `label:role=*` | nodes with a label (the value may use wildcards) |
| `'!le0101'`, `'!group:workload-*'` | leaves those out (only `!` terms: everything else) |

topobuild labels every node it writes into the topology:

| Label | On | Values |
|---|---|---|
| `role` | every node | `leaf`, `spine`, `plane`, `workload` |
| `pod` | leaves, spines, workloads | pod number |
| `plane` | plane routers | plane number |
| `workload-kind` | workloads | the kind (`linux`, `frr`, `bmp`, ...) |

Its groups work too: `group:leaf`, `group:spine`, `group:plane`,
`group:workload-<kind>`. (Labs deployed before topobuild wrote labels
have only the groups; build and deploy again for the labels.)

`--list` (`-l`) shows the nodes a selection picks, and runs nothing:

    labexec mylab label:pod=2 '!label:role=leaf' --list

    sp0233	clab-mylab-sp0233	spine	linux	pod=2,role=spine
    ...

## The command

- `-c 'COMMAND'`: a vtysh command, for FRR. Repeat it for several, run in
  order in one vtysh: `-c 'show bgp summary' -c 'show ip route summary'`.
- Or anything after `--`, run with `docker exec` in each container,
  without a shell: `-- ip -br link`. For pipes or several commands, run a
  shell yourself: `-- sh -c 'ip -br link | grep -c UP'`.

Each container gets the same command. Commands run 32 at a time
(`-j N`); a container that takes longer than 60 s (`-t SECONDS`) is
given up on (the docker client is stopped; what it started in the
container may go on).

## The output

Unless `--no-save`, each run writes a folder, by default
`labexec/<lab>/<UTC time>[-NAME]` under the current folder (`-n NAME`
adds a name, `-o DIR` picks the folder):

- `<node>.json` if the output is JSON (e.g. vtysh `show ... json`), else
  `<node>.txt`;
- `<node>.err` when the command wrote to stderr;
- `summary.tsv`: the command, the selection and when, then one line per
  node: node, container, status (`ok`, `exit N: <first line of
  stderr>`, `timed out`), seconds, bytes of output.

`-p` also prints each node's output to the terminal, under a line naming
the node; `-p --no-save` is a quick look.

The summary goes to stderr, with the first few failures. Exit status: 0
when every node ran the command successfully, 1 when any failed (the
output is still saved), 2 when nothing was run (bad arguments, no lab, no
node matches).

## Examples

Counters before and after an event:

    labexec mylab all -c 'show bgp summary json' -n before
    # ... the event ...
    labexec mylab all -c 'show bgp summary json' -n after
    diff <(jq .ipv6Unicast.peers labexec/mylab/*-before/le0101.json) \
         <(jq .ipv6Unicast.peers labexec/mylab/*-after/le0101.json)

Debugs on across a pod, then off (with topobuild, the output goes to each
router's `logs/frr/<router>/frr.log`):

    labexec mylab label:pod=2 -c 'debug bgp updates' --no-save
    labexec mylab label:pod=2 -c 'no debug bgp updates' --no-save

Failure injection (the FRR image has `ip` and `tc`). Taking an interface
down at one end makes the other end lose carrier too, so both routers
see the link fail at once:

    labexec mylab le0101 -- ip link set eth01 down
    labexec mylab le0101 -- ip link set eth01 up

Delay or loss on one end of a link, with netem:

    labexec mylab le0101 -- tc qdisc add dev eth02 root netem delay 50ms
    labexec mylab le0101 -- tc qdisc change dev eth02 root netem loss 5%
    labexec mylab le0101 -- tc qdisc del dev eth02 root

Tried on 2 pods: eth01 down on le0101 showed `NO-CARRIER` on sp0133's end
and the BGP session between them went down within 3 s; 50 ms of netem
delay gave pings of 50.1 ms.

## Limits

- Containers only: `docker exec` must work in the node. containerlab's
  VM-based kinds (vrnetlab) need SSH instead.
- `labexec` collects output; it doesn't read it. Comparing before and
  after is up to you (jq, diff, a script).
- Every container gets the same command; for per-node commands, run it
  once per node or use `sh -c` with the container's own hostname.
