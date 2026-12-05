# topobuilder to-do list

Checklist of what's left to do. Decisions and history are in WORKLOG.md.
Tick items off as they're finished; add new ones as they come up.

## Now: identifiers and numbering

- [x] Choose the plane router prefix: `fa` ("l" is easily misread as "1")
- [x] Fix pod-to-fabric address order in definitions.txt to
      `3fff:2:[spine]:[fabric]::` (matches both templates)
- [x] Rule: no zero padding in IPv4 octets (`10.10.1.1`, not `10.10.01.01`)
- [x] Workloads: deferred to a later, separate script
- [x] Remove or update the old "change list" sections at the end of
      definitions.txt

## Housekeeping

- [x] Install Rust (rustup) — done by user; cargo/rustc 1.100.0
- [x] Convert CRLF to LF in leaf, spine, and plane templates
- [x] Strip IS-IS lines from leaf, spine, and plane templates (saved in
      tests/fixtures/isis-pod.conf and isis-plane.conf)
- [x] Move the current full templates to tests/fixtures/ (originals removed)
- [x] `git init` (branch main, .gitignore for target/ and lab/)
- [x] Add git remote (origin = github.com/riw777/topobuild, initial commit pushed)

## Stage 1 — FRR configuration generation (Rust)

- [ ] Build takes a lab folder (`topobuild path/to/lab --pods N`), reads
      templates/ and writes build/ inside it (see docs/lab-format.md)
- [x] Define the lab folder layout (docs/lab-format.md)
- [ ] Refuse lab names other than letters, digits, `-`, `_`
- [x] Move daemons.txt and vtysh.conf into examples/baseline/templates/
- [ ] Example lab examples/baseline/: write leaf/spine/plane .j2 (stage 1c);
      tests build it and compare against tests/fixtures/
- [ ] Templates get raw IDs (pod, spine, plane, leaf, device id) and do
      their own arithmetic; no policy (e.g. AS numbers) computed in Rust
- [ ] Templates get each node's name and IDs, so a lab can single out one
      router (`{% if name == "le0302" %}`)
- [ ] minijinja strict undefined: fail the build on unknown variables

- [x] 1a. Crate skeleton
- [x] 1a. Sizing: pods (2–32) -> minimum planes, with unit tests
- [ ] 1b. Data model: nodes (name, IDs, loopbacks)
- [ ] 1b. Data model: links (ports, peer, peer port, addresses)
- [ ] 1b. Unit tests against definitions.txt and pod-template.yaml wiring
- [ ] 1c. Minimal minijinja templates: leaf, spine, plane
- [ ] 1c. Render frr.conf for every router
- [ ] 1c. Check: a 5–8 pod build reproduces the current templates
      (apart from agreed fixes)
- [ ] 1c. Document the variables available to templates
- [ ] User review and sign-off on stage 1

## Stage 2 — containerlab YAML generation (separate module)

- [ ] Topology template (minijinja): nodes, groups, links, management network
- [ ] Groups: kind, FRR image, binds for frr.conf, daemons, vtysh.conf
- [ ] Take daemons and vtysh.conf from the lab's templates/, not the top level
- [ ] Management network: 10.99.0.0/16, 3fff:99:99::/48
- [ ] Check against pod-template.yaml wiring
- [ ] User review and sign-off on stage 2

## Stage 3 — build command and containerlab deploy

- [ ] Single build command calling the config and YAML modules
- [ ] Don't wipe build/ while the lab is deployed (refuse, or destroy first)
- [ ] Pull an FRR image
- [ ] Confirm containerlab accepts `eth01`-style interface names
- [ ] Deploy a small topology (2 pods, 80 routers)
- [ ] Check links are up and addresses are correct
- [ ] Try larger sizes; find the host's practical limit
- [ ] User review and sign-off on stage 3

## Stage 4 — routing (second set of scripts)

- [ ] User to specify the three routing protocol options
- [ ] Bring back IS-IS config (reference: tests/fixtures/isis-pod.conf,
      isis-plane.conf)
- [ ] BGP: AS numbering from definitions.txt, buildable more than one way
      (unique AS per spine vs. one AS for all spines in a pod) — done in
      templates, not in Rust
- [ ] (details to be added)

## Later / maybe

- [ ] Workloads script: adds workload hosts for various kinds of tests
      (decide count per leaf, leaf ports eth17–32, numbering from 65 —
      more than 35 per pod overflows 2 digits)
- [ ] Workload type: route generator (FRR with sharpd + a routing
      protocol), peering with its leaf over a workload port
- [ ] Leaf templates: peering on workload ports (needs to know which ports
      have workloads attached)
- [ ] Post-deploy route injection step (`sharp install routes ...` via
      docker/containerlab exec; runtime only, lost on restart)
- [ ] Document the no-tool-change alternative: `sharpd=yes` in the lab's
      daemons and `redistribute sharp` on chosen leaves in leaf.conf.j2
- [ ] 64-port device support
- [ ] Oversubscription other than 1:1
- [ ] Per-lab settings file (lab.yaml) passed to templates
- [ ] Shared base templates with per-lab overrides
- [ ] Parallel links (fewer than 16 routers per plane)
