# topobuild

Builds and runs containerlab labs of FRR routers. Three kinds of
topology so far, each with its own program:

- `butterflybuild`: a butterfly (pod and plane) data centre fabric, from 2 to
  32 pods (80 to 1,280 routers).
- `railbuild`: an AI-cluster rail fabric whose edge is the servers' NICs:
  rail-only, rail-optimized or multi-plane, around 256 routers (512 at
  most).
- `dragonflybuild`: a dragonfly: groups of fully meshed routers joined by
  global links, one between each pair of groups, around 256 routers
  (512 at most).

Others (a classic leaf-spine, small provider, ...) are planned. All the programs have the same
commands; the examples below use `butterflybuild`.

Each lab is a folder of editable templates for the routers' base
configuration. Labs can change those templates freely, including doing
things wrong on purpose, to show the effect in a running network, without
changing the program.

## Requirements

- Linux with Docker
- [containerlab](https://containerlab.dev) (tested with 0.83)
- Rust 1.88 or later, to build the programs
- Root, or membership of containerlab's `clab_admins` group, to deploy
- Raised kernel IPv6 neighbor table limits for anything but tiny labs
  (see [docs/usage.md](docs/usage.md#host-setup))

## Install

    git clone <this repository>
    cd topobuild
    cargo install --path butterflybuild
    cargo install --path railbuild
    cargo install --path dragonflybuild
    cargo install --path core

This puts `butterflybuild`, `railbuild` and `dragonflybuild` in `~/.cargo/bin`, then `routegen`
and `labexec` (below). Earlier versions installed the butterfly
program as `topobuild`; `cargo uninstall topobuild` removes it.

## Layout

A Cargo workspace (see
[docs/design/core-interface.md](docs/design/core-interface.md)):

- `core/`: the `topocore` library, what every topology tool shares: lab
  folders, rendering, the containerlab topology, deploy, routing apply,
  checks and the command line; and the `labexec` and `routegen`
  programs.
- `butterflybuild/`: the butterfly tool: its sizing, naming, addressing and
  wiring, workload placement, bring-up order, and starters.
- `railbuild/`: the rail tool: its sizing, naming, addressing and wiring,
  bring-up order, and starters; its design is
  [railbuild/definitions.txt](railbuild/definitions.txt).
- `dragonflybuild/`: the dragonfly tool, laid out as railbuild; its
  design is [dragonflybuild/definitions.txt](dragonflybuild/definitions.txt).

## Quick start

    butterflybuild new mylab                  # creates ./mylab from the baseline starter
    # optional: edit mylab/lab.yaml and mylab/templates/*
    butterflybuild build mylab                # writes mylab/build/
    butterflybuild deploy mylab               # deploys with containerlab, then checks every link
    butterflybuild routing apply mylab isis   # adds IS-IS, from the routing set mylab/routing/isis/
    butterflybuild destroy mylab

Routers boot with only interfaces and loopbacks; routing comes from a
routing set (a folder of templates in the lab's `routing/`), applied to
the running lab. `butterflybuild routing list mylab` shows the sets.

## Documentation

- [docs/usage.md](docs/usage.md): using the programs: the commands, host
  setup, running several labs, troubleshooting.
- [docs/lab-format.md](docs/lab-format.md): reference for what's in a lab
  folder, whichever program builds it: `lab.yaml` settings, template files
  and variables, routing sets, and what the build writes.
- [docs/butterflybuild.md](docs/butterflybuild.md): butterfly labs: their
  settings, roles and variables, bring-up order, starter routing sets,
  and workloads.
- [docs/railbuild.md](docs/railbuild.md): rail labs: the variants, their
  settings, roles and variables, bring-up order, starter routing sets,
  and the live check.
- [docs/dragonflybuild.md](docs/dragonflybuild.md): dragonfly labs: their
  settings, wiring, variables, bring-up order, starter routing sets, and
  the live check.
- [docs/routegen.md](docs/routegen.md): `routegen`, which writes sets of
  static routes in FRR's form (for workloads in a lab, or any FRR config).
- [docs/labexec.md](docs/labexec.md): `labexec`, which runs a command in
  many containers of a running lab at once and keeps each one's output
  (snapshots, debugs, failure injection); works on any containerlab lab.
- [docs/scaling.md](docs/scaling.md): how big a lab will fit: memory,
  processors and time per lab size and routing set, measured and
  estimated.
- [butterflybuild/definitions.txt](butterflybuild/definitions.txt): the butterfly's design: naming,
  numbering, wiring and addressing;
  [railbuild/definitions.txt](railbuild/definitions.txt) is the rail fabric's,
  [dragonflybuild/definitions.txt](dragonflybuild/definitions.txt) the dragonfly's.
- `butterflybuild/starters/`: starter labs built into butterflybuild
  (`butterflybuild new --from <name>`);
  `butterflybuild/starters/baseline/templates/` is a working example, and `butterflybuild/starters/baseline/routing/isis/` an
  example routing set. `railbuild/starters/` and `dragonflybuild/starters/` hold the
  other programs'.

## Testing

    cargo test                   # the whole workspace; no Docker needed

- `butterflybuild/tests/routing.rs` and most other tests check the programs,
  using their own fixtures (`butterflybuild/tests/fixtures/`); `core/tests/`
  has labexec's and routegen's.
- `butterflybuild/tests/starter_sets.rs` checks the starters' routing sets: each is
  copied into new labs and renders for every router; the eBGP sets' AS
  numbers follow definitions.txt. Change or add sets freely; these only
  fail if a set is broken.
- `railbuild/tests/` checks the worked examples in railbuild's
  definitions.txt, and builds and renders a lab of each variant;
  `dragonflybuild/tests/` does the same for the dragonfly, and checks
  its global wiring at every size.

Whether routing sets actually work is checked on a deployed lab, which
`cargo test` doesn't do. Run it when you change a set (Docker,
containerlab and `cargo build` needed; about 5 minutes for 2 pods):

    python3 -I butterflybuild/tests/live.py                # every baseline set, 2 pods
    python3 -I butterflybuild/tests/live.py --sets isis --pods 3 --keep
    python3 -I railbuild/tests/live.py                # every set on each rail variant
    python3 -I dragonflybuild/tests/live.py           # every set on two dragonfly sizes

It deploys a throwaway lab (its own address block and management subnet),
applies each set, waits until every leaf reaches every loopback, checks
that applying the set again changes nothing, prints a table of apply and
convergence times, and destroys the lab.
