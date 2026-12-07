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

- [x] Build takes a lab folder (`topobuild build path/to/lab --pods N`), reads
      templates/ and writes build/ inside it (see docs/lab-format.md)
- [x] Define the lab folder layout (docs/lab-format.md)
- [x] Refuse lab names other than letters, digits, `-`, `_`
- [x] Move daemons.txt and vtysh.conf into starters/baseline/templates/
- [x] Starter lab starters/baseline/: write leaf/spine/plane .j2 (stage 1c);
      tests build it and compare against tests/fixtures/
- [x] Templates get raw IDs (pod, spine, plane, leaf, device id) and do
      their own arithmetic; no policy (e.g. AS numbers) computed in Rust
- [x] Templates get each node's name and IDs, so a lab can single out one
      router (`{% if name == "le0302" %}`)
- [x] minijinja strict undefined: fail the build on unknown variables

- [x] 1a. Crate skeleton
- [x] 1a. Sizing: pods (2–32) -> minimum planes, with unit tests
- [x] 1b. Data model: nodes (name, IDs, loopbacks)
- [x] 1b. Data model: links (ports, peer, peer port, addresses)
- [x] 1b. Unit tests against definitions.txt and pod-template.yaml wiring
- [x] 1c. Minimal minijinja templates: leaf, spine, plane
- [x] 1c. Render frr.conf for every router
- [x] 1c. Check: a 5–8 pod build reproduces the current templates
      (only difference: no leading blank line in spine/plane output)
- [x] 1c. Document the variables available to templates
- [x] User review and sign-off on stage 1

## Stage 2 — containerlab YAML generation (module in the same program)

One command builds configs and YAML together: `topobuild build <lab> --pods N`
writes build/topology.clab.yaml alongside build/configs/. Topology
template is built into the program (not per lab).

- [x] Topology template (minijinja): nodes, groups, links, management network
- [x] Groups: kind, FRR image, binds for frr.conf, daemons, vtysh.conf
- [x] Take daemons and vtysh.conf from the lab's templates/, not the top level
- [x] Management network: 10.99.0.0/16, 3fff:99:99::/48
- [x] Check against pod-template.yaml wiring
- [x] `topobuild new <lab> [--from starter]`: create a lab folder from a
      starter built into the program (starters/); `topobuild starters`
- [x] User review and sign-off on stage 2

## Stage 3 — build command and containerlab deploy

- [x] Don't wipe build/ while the lab is deployed: `build` refuses if
      Docker has containers labelled containerlab=<lab>
- [x] Pull an FRR image and pin its version as the --image default
      (quay.io/frrouting/frr:10.7.1; quay has no `latest` tag)
- [x] Confirm containerlab accepts `eth01`-style interface names
- [x] Check whether containerlab merges group and node binds: it does
      (0.83); daemons/vtysh.conf binds moved to the groups
- [x] Host neighbor table too small (gc_thresh3 1024): `build` warns with
      the sysctl fix; documented in docs/usage.md
- [x] User: raise the IPv6 neighbor table limits on this host (root)
- [x] `topobuild check <lab>`: addresses vs frr.conf, ping every link
- [x] `topobuild deploy <lab> [--no-check] [-- clab args]`: host check
      (raises limits if root, else stops with the fix), containerlab
      deploy, then check with retries
- [x] `topobuild destroy <lab> [-- clab args]`
- [x] ~~Test the root path of `deploy` (raising limits) with sudo~~:
      dropped; the limits and the fix are documented in usage.md
      (Host setup), and the non-root path stops with the fix text
- [x] Two labs at once: per-lab mgmt_ipv4 and ipv6_prefix in lab.yaml;
      tested two 2-pod labs deployed side by side
- [x] lab.yaml per lab (pods, image, ipv6_prefix any /24 or larger,
      mgmt_ipv4); `new` writes it, `build` reads it, flags override
- [x] Deploy a small topology (2 pods, 80 routers): 47 s, all running
- [x] Check links are up and addresses are correct: 2 pods, 2048
      interfaces ok, 1024/1024 links answer (after raising the limit)
- [ ] Try larger sizes; find the host's practical limit (16 pods ok;
      32 pods hit the 1024-port bridge limit on the mgmt network)
- [x] `management: false` in lab.yaml (network-mode none); `build` and
      `deploy` warn over 1023 routers (24+ pods). Live: 2 pods without
      management, 1024/1024 links
- [ ] Rerun 32 pods with `management: false`
- [ ] User review and sign-off on stage 3

## Stage 4 — routing, applied to a running lab

Labs boot with base configs only (interfaces, loopbacks; all routing
daemons running). Routing is applied afterwards, in paced batches, from
routing templates. Options: IS-IS only; eBGP only; IS-IS underlay with
an eBGP loopback-to-loopback overlay. Each should be buildable badly and
well, so labs show how optimizing changes the routers' work.

- [x] User to specify the three routing protocol options
- [x] Boot daemon set: zebra, mgmtd, bgpd, isisd, bfdd, staticd (33 MiB
      per idle router; documented in lab-format.md)
- [x] 4a. `build` writes build/routers.json (every router, same fields as
      the templates, plus container and base config path)
- [x] 4b. Routing sets: routing/<set>/ (set.yaml + leaf/spine/plane
      templates writing only the routing part); set.yaml description,
      needs, vars (knobs, `--var` overrides); extra variables routers,
      by_name, vars; sets stack in order; `routing list`, `routing
      render` (build/routing/<router>.conf); starter set `isis`;
      frr.conf mounted read-only
- [x] 4c. `topobuild routing apply <lab> <set>...`: one docker exec per
      router (32 parallel, config on stdin): --test (counts), --reload
      --confdir /tmp/topobuild (no `write`), --test again (leftovers).
      Success = config matches afterwards (frr-reload exits 1 when
      removing sections; reported as a note). Live on 2 pods: isis 3.1 s
      to apply, re-apply 0 changes, isis <-> ebgp-3 switching both ways
- [x] Test split: program tests use tests/fixtures/routing/ (t-base,
      t-probe, t-needs-ospf); tests/starter_sets.rs checks starters
      generically (copied as in repo, every set renders at 2 and 5 pods,
      eBGP AS numbers); tests/live.py deploys a throwaway lab and checks
      every set (apply, leaves reach all loopbacks, re-apply clean)
- [x] 4d. Batches (by count or group: planes, spines, leaves pod by pod)
      and a settle check before the next batch.
      - [x] `active` per interface in routing templates (Renderer::render
            with a link rule); starter and fixture sets loop
            `for i in interfaces if i.active`; warning for sets that
            never use it
      - [x] staged plan (src/plan.rs, `--batches plan|all`, default
            plan; order confirmed by user): planes in steps of 32, then
            per pod inside (leaves + spines' leaf links) and uplinks;
            routers already at their full config are skipped (one
            `--test` each), so re-apply = nothing to do and a failed
            run can be resumed; stops after a step with failures
      - [x] settle between steps (src/settle.rs): protocol-independent
            only. Lab CPU from cgroup cpu.stat every 1 s under idle×1.5
            + 0.5 (idle measured 3 s before the first step) and route
            counts (`show ipv6 route summary json`, ≤16 sampled routers:
            first/last leaf and plane + spread over the step, every 5 s)
            unchanged for `quiet`; set.yaml `quiet` (isis: 40), longest
            of stacked sets, `--quiet` overrides, default 15; stop on
            `--settle-timeout` (600) or <15% host memory free; `--no-wait`.
            Step line: lab CPU-s from apply start, peak while waiting,
            sampling execs (~45 ms each)
      - [x] at scale (16 pods): fixed threshold failed as idle grows
            with routing -> threshold re-derived after each step from
            its quiet window; docker exec timeouts
      - [x] switching / removing sets at scale (user: reverse order):
            `routing clear` (pod by pod from the last, planes last),
            apply clears routers running other sets first
            (build/applied.json), `--in-place` to skip
      - [x] 16-pod scale with hunt-controlled sets (user: ebgp-0 for
            small/mid labs; ebgp-3 working implies ebgp-1/-2): isis,
            switch to ebgp-3 (clear-first), clear: all settled, full
            reachability (numbers in WORKLOG)
      - [x] docs/scaling.md from the 16-pod and 2-pod runs (user: no
            more measuring for now; 8 and 32 pods moved to Measurement
            later)
      - [x] control and records: `--step` (Enter / a / q; needs a
            terminal), Ctrl-C (first: stop after the step, at once while
            waiting; second: quit; docker exec in its own process group
            so reloads finish), per-step log appended to
            <lab>/logs/routing-apply.csv (kept across builds), final check
            that every leaf reaches every loopback (`--no-check`)
      - [x] parts of the lab (user): `--only planes,podN,podN-M`,
            `--no-uplinks`, `routing plan` lists the steps; routers
            outside keep what they have; up-to-date check only asks the
            picked routers
      - Measurement must be cheap (user): no full-table polling of every
        router.
      - main signals from the host, no docker exec: per-router CPU from
        cgroup v2 cpu.stat (/sys/fs/cgroup/system.slice/docker-<id>.scope),
        host PSI and memory; settled = lab CPU back near idle
      - routing state: small summaries (`show ipv6 route summary json`)
        from a sample of routers, every 5-10 s
      - protocol counters (BGP messages, SPF runs, LSPs) once before and
        once after each batch
      - full reachability check once, after the last batch
      - record the poller's own CPU time; report it beside the routers'
      - first: measure the cost of one docker exec + vtysh and of reading
        all cgroup files on a 2-pod lab, then set intervals and sample size
      - lessons from reference/old-scripts (enable_isis.py,
        enable_plane_isis.py): adjacencies form when the *second* end of
        a link is configured, so configure one side first (no effect),
        then batch the other side; pace on CPU busy from /proc/stat over
        a few seconds (max ~20%), load average only as a backstop; poll
        one end of each link, only routers still short, every 5 s
      - IS-IS hello-multiplier 20 (60 s hold): old load tests showed busy
        routers dropping adjacencies and flap cascades with the default.
        Decided (user): starter keeps FRR's default; optional knob
        hello_multiplier (null = omitted), noted in usage.md
        troubleshooting. Watch for flaps in the scale runs
- [x] 4f. eBGP starter sets: ebgp-0-unique-as, ebgp-1-pod-spine-as,
      ebgp-2-plane-as, ebgp-3-leaf-filter (cumulative hunt reduction
      stages; dotted AS numbers from definitions.txt). Live on 2 pods:
      all 1024 sessions, leaves reach all 79 loopbacks, 16-way ECMP,
      switching between sets works, second reload clean
- [x] 4g. isis-tuned starter set: (user asked; built, not tested live): 
      timers on every router (lsp-timers gen 5 / refresh 65000 / lifetime
      65535, spf-delay-ietf + spf-interval 5), quiet 20. Note: the
      starter isis already advertises passive (loopbacks) only
- [x] 4h. IS-IS + eBGP sets: IS-IS underlay with eBGP loopback-to-loopback
      overlay. User: overlay carries a leaf prefix (workload block
      3fff:3:[leaf]::/48, new template variable `workload_prefix`,
      blackhole static + network); sessions via the spines only, IPv6
      loopback to loopback (update-source lo, ebgp-multihop knob, default
      2) over IS-IS; same AS numbers and hunt controls as ebgp-3. Set
      `ebgp-overlay-spines`, stacked on isis or isis-tuned (set.yaml
      `stacks_on`: warning if no underlay comes first). Live on 2 pods
      (tests/live.py takes isis+ebgp-overlay-spines): both stacks ok,
      every leaf has all 31 other workload blocks in BGP, re-apply clean
      - other layouts (leaf full mesh, via plane routers) not chosen for
        now
- [x] Decided (user): no allowas-in. Every leaf has its own AS, so
      leaf-to-leaf reachability never needs it; routers sharing an AS
      (spines in a pod, plane routers in a plane) not reaching each
      other's loopbacks is expected
- [x] IPv4 loopbacks. Decided (user): peering stays IPv6 only (loopback to
      loopback in the overlay); IPv4 never in IS-IS; IPv4 loopbacks
      advertised in BGP over the IPv6 sessions (RFC 8950, capability
      extended-nexthop), knob `ipv4_loopbacks` (default on) in all five
      BGP sets; apply's reach check covers IPv4 when advertised. Built and
      render-tested. Live: 2 pods ebgp-3 and isis+overlay (IPv4 routes
      over IPv6 next hops, ping loopback to loopback ok); 4 pods
      isis+overlay ok (159 loopbacks both families, 63 workload blocks).
      User: IS-IS + BGP only up to 4 pods until the CPU picture is
      reviewed (4 pods: 1.13 CPUs at rest, mostly isisd + zebra)
- [x] BGP: AS numbering from definitions.txt, buildable more than one way
      — done in templates (the ebgp-* sets), not in Rust

## Unnumbered Links
(Closed by user 2026-12-06; the link-local ping was then built, the other
two were not: `routing apply` already checks loopback reachability from
the leaves.)
- [x] `check`: for interfaces with no address in frr.conf (unnumbered
      labs; see docs/lab-format.md "Unnumbered links"), test the link
      with IPv6 link-local ping. Built: far end's link-local read in the
      same `ip` call, pinged as fe80::...%<near iface>. Live on 2 pods
      unnumbered: 1024 of 1024 over link-local; numbered lab unchanged
- [x] `check`: loopback-to-loopback reachability step (needs routing);
      in shared-AS eBGP sets, same-AS routers can't reach each other's
      loopbacks by design: test from the leaves, or know which pairs are
      expected to fail
- [x] `check` and routing apply depend on `sh`, `ip`, `ping` in the
      image; shell-less (vtysh-only) images would need another way in
      (vtysh `show interface json` + vtysh `ping`, which still needs a
      ping binary; or nsenter from the host as root)

## Workload additions

Model (discussed with user 2026-12-06): a workload = kind (image +
templates) + attachment (one leaf port, two leaves, or the management
network). Workload subnets: 3fff:3:[leaf device id]:[port]::/64, inside
the leaf's workload block (what ebgp-overlay-spines advertises).

- Decided (user 2026-12-06): workloads described by rules in an optional
  `workloads.yaml` in the lab folder (YAML; JSON also accepted, being
  YAML): each rule = kind, count, leaves (all / podN / podN-M / router
  names, as `--only`), attach (single or leaf pair). Deterministic
  numbering in pod, leaf, port order (not rule order); adding or
  removing workloads may renumber later ones in the same pod
  (document). Each kind = a folder of templates in the lab, like
  routing sets
- Build stages (2026-12-06):
  - [x] W1. workloads.yaml rules -> placed workloads (src/workloads.rs):
        kind, count (per leaf or leaf pair), leaves (all / podN / podN-M /
        leaf names, string or list), attach single|pair (pairs le01+le02,
        le03+le04, ...; picked if either leaf is selected; same port on
        both). Ports 17-32 in rule order; numbers from 100 per pod in
        leaf, port order. Role::Workload (wk, device id 01100), addresses
        per definitions.txt (loopbacks; link addresses come with the
        topology in W2). 7 unit tests; 103 tests in all, clippy clean
  - [x] W2. Kind folders (workloads/<kind>/: kind.yaml = description,
        image (default lab image), cmd, binds (.j2 rendered per workload),
        exec), rendered into build/workloads/<name>/; containerlab group
        workload-<kind> + node per workload + links; routers.json
        `workloads` + each router's `workload_ports`; leaf template
        variable `workload_ports` (separate from `interfaces`); starter
        kinds linux (FRR image, `cmd: sleep infinity`, setup.sh) and
        sharpd; starter workloads.yaml with no rules; leaf template
        addresses workload ports + static IPv4/IPv6 routes to each
        workload's loopbacks. Live 2 pods: exec runs, every workload
        reaches its leaf in IPv6 and IPv4. Ubuntu image (Dockerfile in
        lab-format.md) tried: one-line change works. 110 tests
  - [x] W3. check covers workloads: planned addresses from routers.json
        (links + IPv6 loopback), leaf pings the workload; one retry per
        ping. Live 2 pods (6 workloads incl. a pair): deploy check 2148
        interfaces / 1031 links ok; a deleted workload address is caught;
        isis + ebgp-overlay-spines: host-to-host IPv6 30 of 30, IPv4 to
        own leaf ok. IPv4 host-to-host and to far leaves waits for W4
        (workload IPv4 /32s not advertised). Fixed on the way: routing
        set after leaf workload statics (final top-level `exit` kept ->
        set rejected); workload IPv6 now sent from the link address (in
        the leaf's /48), not lo
  - [x] W4. Workload routes in the fabric. kind.yaml `bgp: true` ->
        `bgp` on workload_ports entries (TemplateVars::new takes kinds).
        Starter frr kind: BGP to its leaf (AS 65004.[device id],
        definitions.txt; `remote-as external`; advertises loopbacks +
        route set via redistribute static minus defaults; ^$ out so never
        transit; `ip protocol any` src = lo v4). All five BGP sets' leaf
        templates: workload loopbacks /32 + /128, workload block /48 when
        the leaf has workloads (overlay: always), peer with bgp
        workloads (asn macro knows workloads); ebgp-3 + overlay tag
        workload routes (community 65004:1) and local-only permits them.
        isis alone carries no workload routes (documented). Live: see
        WORKLOG
  - [x] W4b. Starter kind `exabgp` (Ubuntu 24.04 + ExaBGP 4.2.21; image
        built from the Dockerfile in the kind folder, lab-exabgp:24.04):
        start.sh (pipes for exabgpcli owned by user exabgp, exec exabgp),
        setup.sh (as linux + accept_ra 0), exabgp.conf.j2 (plain AS
        numbers, leaf AS as the baseline sets number leaves, nexthop
        ipv4 unicast ipv6, loopbacks + route set via `lines`/`split`);
        `bgp: true`. lab-format "Changing routes at runtime: ExaBGP".
        Live 2 pods, ebgp-3: session up, route set + runtime
        announce/withdraw reach the planes; check + pings ok. Note: one
        family per `attributes ... nlri` command
  - [x] W5. Dual-homed (pairs): linux/exabgp setup.sh: ECMP default
        routes (nexthop per link, IPv4 via inet6) +
        ignore_routes_with_linkdown; frr: static defaults via both
        leaves, BGP to both (multipath-relax, ^$ out). Bug found live:
        leaf statics to workload loopbacks resolved via the set's /48
        blackhole when the port went down (leaf kept advertising) ->
        interface named in the statics (leaf base template; frr kind
        defaults too). Live 2 pods ebgp-3: each leaf of each dual host
        taken down in turn: <= 1 ping lost (200 ms) v4 and v6; re-apply
        clean. lab-format "Dual-homed workloads"
- [x] Design: count per leaf, naming and numbering (leaf ports eth17–32;
      decided (user): names wk[pod][3-digit number], numbers 100-999 per
      pod, e.g. wk01100; addresses in definitions.txt: per-port /64
      3fff:3:[leaf]:[port]::[number], loopback kind 12
      3fff:12:12:[pod]:[number]::[number], IPv4 loopback
      10.12.[pod].[number - 100] (max 256 per pod, noted in
      lab-format.md); document in usage.md once built),
      declared in lab.yaml or a separate file; workloads script vs. part
      of build/deploy
- [x] Leaf templates: know which ports have workloads (template
      variables), configure those ports and any peering on them

Kinds, single-homed (one leaf port):
- [x] Linux host (W2, starter kind `linux`): address on its workload subnet, default route to its
      leaf. Other images cover traffic generators (iperf3), test
      clients, service endpoints. IPv4: /32 on lo, `ip route add default
      via inet6 <leaf link address>`, so the image needs full iproute2
      (busybox `ip` may not take `via inet6`); leaf side: static IPv4
      route with IPv6 next hop (verified in FRR 10.7.1: staticd accepts
      it, kernel installs `via inet6`) advertised into BGP
- [x] FRR instance (W2/W4, starter kind `frr`): own frr.conf + daemons, peers with its leaf over the
      workload port. Route generator = sharpd on; same kind covers
      anycast service instances, an outside route reflector / route
      server, BGP-speaking hosts (e.g. Kubernetes nodes)
      - Dropped: sharpd isn't in any packaged FRR (needs a source
        build). Replaced by static route sets (W3b, routegen) and ExaBGP
        at runtime (W4b)
- [x] Route replay feeder: no new code; mrtparse's mrt2exabgp.py
      converts an MRT RIB dump to ExaBGP commands, fed to an exabgp
      workload's pipe. Documented in lab-format.md ("Replaying real
      routes"); tried with RIS rrc26 (50k v4, 20k v6). Update-file
      (churn) replay untested; script needs fixes for it

Dual-homed (two leaves, normally a leaf pair in one pod; attachment, not
a kind). Shared: wiring for a workload with two links.
- [x] FRR, dual-homed (W5) = routing on the host: loopback service address,
      BGP to both leaves, ECMP by multipath, failover by session drop or
      BFD. Nothing special for the fabric beyond the second link
- [x] Linux, dual-homed (W5) = static on the leaves: loopback service address,
      default route with two next hops; each leaf needs a static route to
      the host's address and advertises it. Failover only on link down
      (veth carrier); a hung host with links up isn't noticed — a "do it
      wrong" lab. BFD would need a daemon on the host (= the FRR case)
- Not planned: layer 2 dual-homing (bonding with MLAG / EVPN
  multihoming) needs a shared L2 segment between leaves, a different
  fabric

## Network Events

In this order (agreed 2026-12-06); each step leaves something usable.

- [x] N1 Router log files (was Syslog collection, Logging collection (1)
      and Router logs). src/logs.rs; base templates log to
      /var/log/frr/frr.log (informational, ms timestamps); topology binds
      ../logs/frr/<router> there; build creates folders (0777) and empty
      frr.log (0666, the lab owner's) because FRR would create it 0600 as
      its own uid; deploy moves logs/frr to logs/frr.previous unless the
      lab runs (logs/routing-apply.csv stays). Syslog folded in: FRR's
      `log syslog` only writes to a local socket (no syslogd in the image).
      usage.md "Router logs". Labs made before this keep their templates:
      they get the folders but log nothing until the lines are added
- [x] N2 BMP collection. A separate add-on set didn't work: `router bgp`
      without an ASN loads, but frr-reload.py treats it as another block
      and removes/re-adds it on every apply. So a `bmp` knob (off) and
      `bmp_monitor` ([pre-policy]) in each of the 5 BGP sets; templates
      add `bmp targets` per workload of kind `bmp` (connect to its lo v6,
      port 1790, source-interface lo). Routing templates now see
      `workloads`. daemons: `-M bmp`. Starter kind `bmp` (Dockerfile on
      pmacct/pmbmpd:v1.8.0 + iproute2, pmbmpd.conf: JSON per router,
      files_umask 022). Kind setting `logs:` binds logs/workloads/<name>/
      (set aside by deploy like router logs). Live 2 pods: 80 sessions,
      re-apply nothing to do, on/off with --batches all changes only the
      BMP lines with no BGP session changes. pmbmpd listen backlog is 1:
      sessions trickle in (~2 min at first bring-up on 2 pods)
- [x] `routing apply`: routers already running the same sets (applied.json)
      change in one step first (plan::changes_first), so a knob change
      doesn't bounce uplinks; others still step; explicit --batches plan
      steps all (batches is now Option). Live 2 pods: bmp on = 1 step,
      320 lines, 0 ADJCHANGE; pod 2 cleared: 48 in one step + pod 2 steps
- [x] N3 Run a command on many nodes: built as a standalone program,
      `labexec` (user: should work on any containerlab lab). Reads
      containerlab's clab-<lab>/topology-data.json (file, clab folder, its
      parent, or a topobuild lab folder); selection: all, names with * ?,
      group:, kind:, label:K=V, ! to exclude, comma lists; -c vtysh or
      -- argv; 32 parallel, 60 s timeout; output folder
      labexec/<lab>/<UTC>[-name] (-2.. if taken): <node>.txt/.json/.err,
      summary.tsv; -p print, --no-save, -l list; exit 0/1/2. topobuild now
      labels nodes (role, pod|plane, workload-kind). docker.rs exec_args.
      docs/labexec.md
- [x] N4 Failure injection, documented in docs/labexec.md: link down at
      one end (peer gets NO-CARRIER, BGP down in 3 s on 2 pods), tc netem
      delay/loss (tc in the FRR image; 50 ms delay -> 50.1 ms pings)

## Rail topology (railbuild)
- [x] `topology:` setting in lab.yaml (only `butterfly` so far)
- [x] Review docs/design/core-interface.md (the core/tool split):
      decisions at its end (one workspace, splittable later; core in
      core/, crate topocore; leaf = NIC, spine; ~256 nodes, 512 max;
      multi-plane first, rail-only supported; SRv6 later)
- [x] Split step 1: fabric.rs (generic Topology/Router/Interface/
      Workload), butterfly.rs converts into it and writes the step order;
      build writes plan.json (parts, phases, link classes, watch);
      apply, clear, plan and reach read it; teardown derived. Verified:
      2- and 3-pod labs with workloads build identical, all routing sets
      render identical, every step activates the same links, live 2-pod
      apply/clear/switch as before. "Step 1 as built" in the design note
      lists what is still butterfly-specific
- [x] Split step 2: workspace with core/ (topocore: library, cli, labexec,
      routegen) and topobuild/ (butterfly, topology, sizing, placement,
      starters; one-line main). cli::Tool trait; settings split (tool
      keys kept raw, read by the tool); role templates checked at build
      and render. Same build/render output as before. "Step 2 as built"
      in the design note
- [x] Split step 3a: Clos definitions (now railbuild/definitions.txt),
      reviewed 2026-12-06: tool closbuild, role fabric (fa), NICs
      le + server id + rail, settings and limits, server links (default
      on for rail-only)
- [x] Split step 3: closbuild, now railbuild (sizing, topology,
      starters baseline with leaf/spine/fabric templates and an isis
      set), no core changes.
      Tests check definitions.txt's examples and build/render each
      variant; railbuild/tests/live.py deploys each variant with isis
- [x] Renamed the butterfly tool topobuild -> butterflybuild (folder,
      crate, program); topobuild is now the project's name only.
      Container paths (/etc/topobuild, /tmp/topobuild) kept;
      definitions.txt moved into butterflybuild/
- [x] Renamed closbuild -> railbuild, topology clos -> rail (every
      variant is wired by rails; `closbuild` kept for a classic
      leaf-spine later)
- [x] Rail routing sets beyond IS-IS: AS numbering reviewed 2026-12-07
      (railbuild/definitions.txt); sets ebgp-0-unique-as,
      ebgp-1-fabric-as, ebgp-2-nic-filter (best practice) and
      ebgp-x-group-as (done wrong). Render tests; live on all three
      variants (railbuild/tests/live.py, every set)
- [x] routing apply: a plan of one step (rail-only) never checked which
      routers already have the config, so re-applying reapplied whole
      and waited to settle. Now checked unless --batches is given;
      live rail-only re-apply says "nothing to do"
- [x] Help and docs per tool: cli::Help (each tool's step order, parts,
      clear order, --no-uplinks wording) patched into routing
      apply/clear/plan help at runtime; core help text generic. Docs:
      lab-format.md now shared only; docs/butterflybuild.md (settings,
      roles, variables, order, starter sets, unnumbered, workloads moved
      there) and docs/railbuild.md (variants, settings, roles, wiring,
      variables, order, sets, knobs, live check)

## Dragonfly topology (dragonflybuild)
- [x] Definitions agreed (2026-12-07): dragonflybuild/definitions.txt.
      No hosts at first; round-robin global wiring only; sets isis and
      ebgp-minimal
- [x] Stage 1: crate, sizing, names, wiring, addresses, plan, base
      template, isis set; tests of the worked examples
- [x] Stage 2: ebgp-minimal set (group AS, iBGP mesh with
      next-hop-self, ^$ on global links); render tests
- [x] Stage 3: live check (tests/live.py) on a small lab
- [x] Docs: docs/dragonflybuild.md, README, usage.md, lab-format.md, design note
- [ ] Later: hosts as workloads; other global arrangements

## Other topologies
- [ ] Classic leaf-spine tool (closbuild?): top-of-rack leaves with
      workload servers, every leaf to every spine, optional leaf pairs
      for dual-homed servers; or a size option on butterflybuild

## Things to add once the basic programs are built
- [ ] Oversubscription other than 1:1
- [ ] Shared base templates with per-lab overrides
- [ ] Parallel links (fewer than 16 routers per plane)

## Research projects using these tools (once they are done)

- [ ] 8-pod series (isis, ebgp-3, ebgp-0) and 32 pods with
      `management: false`, to firm up docs/scaling.md
- [ ] isis-tuned vs. isis at scale (steady CPU, step costs)
- [ ] ebgp-0 vs. ebgp-3: at 16 pods ebgp-0 came up but clearing one pod
      set off a fabric-wide hunting storm (WORKLOG); stage 3's effect
      shows in update counts (4e), not route tables
- [ ] Scale series (4, 8, 16, ... pods) with routing on: memory per
      router, convergence time, CPU pressure; extrapolate the host's limit
      before deciding anything about splitting
- [ ] Protocol counters (BGP messages, SPF runs, LSPs) before and
      after each step, from running daemons only, added to the per-step
      log = comparison data (modes and the log itself are in 4d). The
      per-step CPU and time already in the log go into docs/scaling.md
- [ ] MRC and SRv6: whether any virtual image does MRC-style packet
      spraying, and the SRv6 static uSID setup (MRC paper: 32-bit locator
      + 16-bit uSIDs, uN shift), on railbuild labs
      https://github.com/ManiAm/DC-AI-MRC might be a possible tool here,
      although it's probably better not to integrate it, just build
      examples using it?
- [ ] Look at CAST
- References: ~/ietf/draft: draft-ietf-idr-fare-00, draft-wang-idr-dpf-01,
  draft-calabria-bpm-ai-fabric-terminology-00, -training-bench-00,
  -inference-bench-00. MRC paper:
  https://cdn.openai.com/pdf/resilient-ai-supercomputer-networking-using-mrc-and-srv6.pdf
  (also https://arxiv.org/abs/2605.04333)
