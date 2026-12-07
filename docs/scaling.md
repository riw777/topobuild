# How big a lab will fit

Rough sizes for butterfly labs, to help choose a lab size for a host. They
come from runs at 2 pods and 16 pods on one host. Everything else is
estimated by fitting those two points, and the tables mark which is which.
Treat the estimates as a guide, not a promise: they depend on the FRR
version, the image, the kernel and the routing set's knobs.

**Measured on:** 32 CPUs and 121 GiB of memory, FRR 10.7.1
(`quay.io/frrouting/frr:10.7.1`), the starter's daemons file (zebra, mgmtd,
bgpd, isisd, bfdd, staticd), containerlab with management on, and the
starter's routing sets with their default knobs.

**How it was measured:** memory is the sum of `memory.current` over the
lab's container cgroups. CPU is read from the same cgroups' `cpu.stat`, so
it covers the routers only, not docker or topobuild. "At rest" is the
average over 30 s once nothing is changing. Bring-up and teardown use the
staged plan (the default), and their figures come from the apply log
(`logs/routing-apply.csv`).

## Lab size

Each pod has 16 leaves and 16 spines, and brings 512 links. The number of
plane routers rises in powers of two (16 per plane, with half as many
planes as pods, rounded up to a power of two). So at the sizes below a lab
has 40 routers per pod, and sizes in between carry a few more plane
routers than that.

| Pods | Routers | Links | Leaves | Deploy time |
|---:|---:|---:|---:|---:|
| 2 | 80 | 1,024 | 32 | about 50 s (est.) |
| 4 | 160 | 2,048 | 64 | 96 s |
| 8 | 320 | 4,096 | 128 | 192 s |
| 16 | 640 | 8,192 | 256 | 392–397 s |
| 32 | 1,280 | 16,384 | 512 | about 13 min (est.) |

At 32 pods the lab needs `management: false`: one Linux bridge holds at
most 1,023 ports (see [lab-format.md](lab-format.md)).

## Memory

### Without routing

Each router with no routing uses about 31 MiB, and that holds from 2 pods
to 16 pods.

| Pods | Memory | Per router |
|---:|---:|---:|
| 2 | 2.5 GiB (measured) | 31.4 MiB |
| 4 | 4.9 GiB (est.) | 31 MiB |
| 8 | 9.8 GiB (est.) | 31 MiB |
| 16 | 19.5 GiB (measured) | 31.1 MiB |
| 32 | 39 GiB (est.) | 31 MiB |

Leave room beyond this for the host itself. `routing apply` stops if less
than 15% of the host's memory is free.

### With each starter routing set

This is the whole lab's memory, at rest, after a staged bring-up.

| Pods | isis | ebgp-3-leaf-filter | ebgp-0-unique-as |
|---:|---:|---:|---:|
| 2 | 2.8 GiB (measured; 35.3 MiB/router) | 2.8 GiB (measured; 35.4) | 2.9 GiB (measured; 37.0) |
| 4 | 5.8 GiB (est.; 37) | 5.6 GiB (est.; 36) | 6 GiB (est.) |
| 8 | 13 GiB (est.; 42) | 11.5 GiB (est.; 37) | 12–13 GiB (est.) |
| 16 | 31.4 GiB (measured; 50.3) | 24.1 GiB (measured; 38.5) | not advised |
| 32 | about 85 GiB (est.; 68) | about 53 GiB (est.; 42) | not advised |

The fits behind the estimates:

- **isis** costs each router about 1.7 MiB plus 0.027 MiB for every router
  in the lab, on top of the base 31 MiB. Every router holds the whole link
  state database, which grows with the lab, so the lab's total grows with
  the square of its size.
- **ebgp-3-leaf-filter** costs each router about 3.5 MiB plus 0.006 MiB
  per router in the lab, on top of the base. Only loopbacks are
  advertised, and the filters keep the tables small.
- **ebgp-0-unique-as** was measured only at 2 pods. Its tables hold more
  paths than ebgp-3's, so the estimates for it are a little higher.

Memory doesn't all come back when routing is cleared: about 2 MiB per
router stays with the daemons. The 2-pod ebgp-3 and ebgp-0 figures, and
the 16-pod ebgp-3 figure, were measured after an earlier set had been
cleared, so they may read a little high.

## Processors

There are two numbers to plan for:

- **At rest:** what the lab uses once routing has converged and nothing
  is changing.
- **Peak while changing:** the highest lab CPU while topobuild waits for a
  step to settle. It covers bring-up, teardown and switching between sets.

Each step's apply also has a short burst of its own. topobuild runs
`frr-reload.py` on up to 32 routers at a time, which costs about 1 CPU-s
per router: up to about 20 CPUs for a few seconds. On a smaller host the
burst just takes longer.

### At rest

| Pods | No routing | isis | ebgp-3-leaf-filter | ebgp-0-unique-as |
|---:|---:|---:|---:|---:|
| 2 | 0.05 (measured) | 0.24 (measured) | 0.14 (measured) | 0.13 (measured) |
| 4 | 0.1 (est.) | 0.8 (est.) | 0.2 (est.) | 0.2 (est.) |
| 8 | 0.15 (est.) | 3 (est.) | 0.4 (est.) | 0.4 (est.) |
| 16 | 0.28 (measured) | 11.1 (measured) | 0.70 (measured) | 0.70 (measured) |
| 32 | 0.55 (est.) | about 45 (est.) | 1.3 (est.) | not advised |

**isis** at rest grows with the square of the lab's size: about
0.000027 × routers² CPUs, which matches both the 2-pod and the 16-pod
measurements. With FRR's default timers, every router's link state packet
is refreshed every 15 minutes and expires after 20. Each refresh floods to
every router, and each one then reruns SPF. More routers means more
refreshes, and each SPF run costs more. At 32 pods this would take more
CPUs than this host has.

The **isis-tuned** set lengthens the refresh interval and lifetime to about
18 hours, and adds SPF back-off timers. It should remove most of this
steady cost, but it hasn't been measured yet.

**BGP** at rest is mostly keepalives, so it grows in line with the number
of sessions.

### Peak while changing

The peak while waiting for a step to settle, in CPUs, on the 32-CPU host:

| Pods | isis | ebgp-3-leaf-filter | ebgp-0-unique-as |
|---:|---:|---:|---:|
| 2 | 0.9 (measured) | 1.0; clearing 1.4 (measured) | 1.7; clearing 7.8 (measured) |
| 4 | about 2 (est.) | about 2 (est.) | about 4; clearing more (est.) |
| 8 | about 7 (est.) | about 4 (est.) | about 10; clearing can fill the host (est.) |
| 16 | 29, the host's limit (measured); clearing about 32 | 8.5; clearing 1.1 (measured) | 21.6 bring-up; clearing filled all 32 CPUs (measured) |
| 32 | more than the host (est.) | about 17 (est.) | not advised |

ebgp-0 gives every router its own AS, so nothing stops path hunting. When
routes are withdrawn, every BGP speaker works through every alternative
path before it gives up. At 16 pods, clearing one pod kept all 32 CPUs
busy for more than 6 minutes, and it was stopped before it finished. The
other eBGP sets add hunt control step by step, and ebgp-3 clears more
cheaply than it comes up. Keep ebgp-0 to small and mid-sized labs, up to
about 8 pods.

### Suggested CPUs

This table is a reading of the two tables above: enough for the peak, with
room for the host. It's an estimate, apart from the 16-pod entries, which
are what this host needed.

| Pods | No routing | isis | ebgp-3-leaf-filter | ebgp-0-unique-as |
|---:|---:|---:|---:|---:|
| 2 | 2 | 4 | 4 | 4–8 |
| 4 | 2 | 4 | 4 | 8 |
| 8 | 4 | 8–12 | 8 | 16 |
| 16 | 4 | 32 (it used all of them) | 12–16 | not advised |
| 32 | 8 | more than 32: use isis-tuned (not measured) | 24 | not advised |

With fewer CPUs, steps take longer to settle, and topobuild waits. If the
lab can't settle at all, topobuild stops at `--settle-timeout`. Busy IS-IS
routers can drop adjacencies, so for a host near its limit see the
`hello_multiplier` knob in [usage.md](usage.md).

## IS-IS with the eBGP overlay

`isis` with `ebgp-overlay-spines` on top, carrying IPv4 loopbacks too
(the default), measured at 4 pods only so far:

| Pods | Memory | Lab CPUs at rest | Peak while changing | Staged bring-up |
|---:|---:|---:|---:|---:|
| 4 | 6.5 GiB (41.3 MiB/router) | 1.13 | 4.6 | 675 s (9 steps) |

Measured per daemon over a minute at rest, most of the CPU went to isisd
and to zebra, which installs what IS-IS computes. bgpd was a small share,
under 0.1 CPUs. So the overlay's cost should grow much as `isis` alone
does (with the square of the lab's size), and `isis-tuned` should be the
underlay for larger labs. Measure before going past 4 pods.

## Time

Each staged run's total time is the sum of its steps, apply and wait
together, taken from the apply log.

| Run | 2 pods | 16 pods |
|---|---:|---:|
| isis bring-up | 230 s | about 55–70 min (most steps settled as a plateau) |
| isis clear | 190 s | 29 min (11,093 CPU-s) |
| ebgp-3 bring-up | 237 s | 29 min (1,511 CPU-s) |
| ebgp-3 clear | about 50 s | 5.5 min (540 CPU-s) |
| ebgp-0 bring-up | 100 s | 34 min (1,865 CPU-s) |
| ebgp-0 clear | 53 s (peak 7.8 CPUs) | one pod: stopped after 7 min at 32 CPUs |
| `destroy` | not timed | 72 s |

Most of a step's time is the settle wait. Each step waits for its set's
`quiet` time (isis 40 s, eBGP sets 15 s) after the last change.
