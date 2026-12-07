#!/usr/bin/env python3
"""Live check of railbuild labs. Not run by `cargo test`.

For each variant (a small lab of each by default), creates a lab from the
baseline starter, deploys it, then for each routing set:
  1. `railbuild routing apply` in steps, waiting for each to settle (must
     succeed on every router);
  2. once apply says the lab has settled, checks that every NIC has a
     route to every other router's IPv6 loopback, and pings them;
  3. applies the set again, all at once (frr-reload.py must find nothing
     to change) and in steps (every router skipped as done).
Each lab is destroyed before the next, even if a step fails (unless
--keep, which keeps the first lab and stops there).

Needs Docker, containerlab and a built railbuild (cargo build). Uses its
own address block and management subnet, so other deployed labs are not
in the way (unless one of them uses the same ones).

    python3 -I railbuild/tests/live.py                         # every set, all three variants
    python3 -I railbuild/tests/live.py --variants rail-only --sets isis --keep

Sets with "-x-" in their name are done wrong on purpose: on a lab with a
fabric tier and no server links, NICs are expected to be short of routes
(reported, not a failure); on a rail-only lab they must reach everything.
"""

import argparse
import json
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
LAB = "rllive"
IPV6_PREFIX = "3fff:e00::/24"
MGMT_IPV4 = "10.95.0.0/16"

# Small labs: groups, servers_per_group, nics_per_server, planes, fabric_per_plane
VARIANTS = {
    "multi-plane": (2, 4, 2, 2, 2),       # 16 NICs, 8 rail switches, 4 fabric
    "rail-optimized": (2, 4, 2, 1, 2),    # 16 NICs, 4 rail switches, 2 fabric
    "rail-only": (1, 4, 4, 1, 0),         # 16 NICs, 4 rail switches, server links
}
KEYS = ["groups", "servers_per_group", "nics_per_server", "planes", "fabric_per_plane"]


def run(cmd, check=True):
    """Run a command, echoing it; return its output (stdout + stderr)."""
    cmd = [str(c) for c in cmd]
    print("$ " + " ".join(cmd), flush=True)
    p = subprocess.run(cmd, capture_output=True, text=True)
    out = p.stdout + p.stderr
    if check and p.returncode != 0:
        raise RuntimeError(f"{cmd[0]} {cmd[1]} failed ({p.returncode}):\n{out}")
    return out


def vtysh_json(container, command):
    p = subprocess.run(["docker", "exec", container, "vtysh", "-c", command],
                       capture_output=True, text=True)
    try:
        return json.loads(p.stdout)
    except json.JSONDecodeError:
        return None


def loopback_routes(container):
    """Routed (not connected/local) IPv6 /128 routes on a router."""
    routes = vtysh_json(container, "show ipv6 route json")
    if routes is None:
        return None
    return {k for k, v in routes.items()
            if k.endswith("/128") and v[0].get("protocol") not in ("connected", "local")}


def nics(routers):
    return [r for r in routers if r["labels"]["role"] == "leaf"]


class Short(RuntimeError):
    """NICs are missing loopbacks."""


def check_reached(routers):
    """Every NIC must have every other router's loopback. Returns the
    range of counts on the other routers, or raises Short."""
    want = len(routers) - 1
    with ThreadPoolExecutor(16) as pool:
        got = list(pool.map(lambda r: loopback_routes(r["container"]), routers))
    counts = {r["name"]: (len(g) if g is not None else -1) for r, g in zip(routers, got)}
    short = [r["name"] for r in nics(routers) if counts[r["name"]] != want]
    if short:
        raise Short(f"settled, but {len(short)} NICs are short of {want} loopbacks: "
                           f"{short[:5]} (e.g. {counts[short[0]]})")
    others = [counts[r["name"]] for r in routers if r["labels"]["role"] != "leaf"]
    return f"{min(others)}-{max(others)}" if others else "-"


def ping_loopbacks(routers):
    """The first NIC pings every other router's loopback, from its own."""
    a = nics(routers)[0]
    src = a["loopback_v6"]
    bad = []

    def ping(b):
        p = subprocess.run(["docker", "exec", a["container"], "ping", "-c", "2", "-W", "2",
                            "-I", src, b["loopback_v6"]], capture_output=True, text=True)
        return b["name"] if p.returncode != 0 else None

    with ThreadPoolExecutor(16) as pool:
        bad = [n for n in pool.map(ping, [r for r in routers if r is not a]) if n]
    if bad:
        raise RuntimeError(f"{a['name']} can't ping {len(bad)} loopbacks: {bad[:5]}")


def test_variant(cb, work, variant, sets, timeout, keep):
    lab = work / f"{LAB}-{variant}"
    results = []
    deployed = False
    try:
        run([cb, "new", lab])
        settings = lab / "lab.yaml"
        text = settings.read_text()
        text = re.sub(r"(?m)^ipv6_prefix: .*$", f"ipv6_prefix: {IPV6_PREFIX}", text)
        text = re.sub(r"(?m)^mgmt_ipv4: .*$", f"mgmt_ipv4: {MGMT_IPV4}", text)
        for k, v in zip(KEYS, VARIANTS[variant]):
            text = re.sub(rf"(?m)^{k}: \d+", f"{k}: {v}", text)
        settings.write_text(text)
        out = run([cb, "build", lab])
        if variant not in out:
            raise RuntimeError(f"built the wrong variant:\n{out}")
        deployed = True
        run([cb, "deploy", lab])
        inventory = json.loads((lab / "build/routers.json").read_text())
        routers = inventory["routers"]
        for s in sets or sorted(p.name for p in (lab / "routing").iterdir() if p.is_dir()):
            r = {"variant": variant, "routers": len(routers), "set": s, "ok": False}
            results.append(r)
            try:
                t0 = time.monotonic()
                out = run([cb, "routing", "apply", lab, s, "--settle-timeout", timeout])
                r["apply_s"] = time.monotonic() - t0
                m = re.search(r"applied to (\d+) of (\d+) routers.*?(\d+) lines added, (\d+) removed", out)
                if not m or m.group(1) != m.group(2):
                    raise RuntimeError(f"apply didn't reach every router:\n{out}")
                r["changes"] = f"+{m.group(3)} -{m.group(4)}"
                wrong = "-x-" in s and variant != "rail-only"
                try:
                    r["others"] = check_reached(routers)
                    if wrong:
                        raise RuntimeError(f"{s} was expected to leave NICs short, but didn't")
                    ping_loopbacks(routers)
                except Short as e:
                    if not wrong:
                        raise
                    r["others"] = "short, as expected: " + str(e).split(": ")[0].replace("settled, but ", "")
                out = run([cb, "routing", "apply", lab, s, "--batches", "all", "--no-wait"])
                if "0 lines added, 0 removed" not in out or "warning" in out:
                    raise RuntimeError(f"applying {s} again changed something:\n{out}")
                # Again, in steps: every router is skipped as already done.
                out = run([cb, "routing", "apply", lab, s])
                if "nothing to do" not in out:
                    raise RuntimeError(f"applying {s} again in steps did something:\n{out}")
                r["ok"] = True
            except RuntimeError as e:
                r["error"] = str(e)
                print(f"FAILED {variant} {s}: {e}", file=sys.stderr)
    except RuntimeError as e:
        results.append({"variant": variant, "routers": 0, "set": "-", "ok": False, "error": str(e)})
        print(f"FAILED {variant}: {e}", file=sys.stderr)
    finally:
        if deployed and not keep:
            run([cb, "destroy", lab, "--", "--cleanup"], check=False)
        if keep:
            print(f"kept: {lab}")
    return results


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--variants", nargs="*", default=list(VARIANTS), choices=list(VARIANTS))
    ap.add_argument("--sets", nargs="*", help="routing sets to test (default: all in the starter)")
    ap.add_argument("--timeout", type=int, default=600, help="routing apply --settle-timeout")
    ap.add_argument("--keep", action="store_true", help="leave the first lab deployed and stop")
    ap.add_argument("--bin", default=str(REPO / "target/debug/railbuild"))
    args = ap.parse_args()

    cb = args.bin
    if not Path(cb).is_file():
        sys.exit(f"{cb} not found; run `cargo build` first")

    work = Path(tempfile.mkdtemp(prefix="railbuild-live-"))
    results = []
    try:
        for v in args.variants:
            results += test_variant(cb, work, v, args.sets, args.timeout, args.keep)
            if args.keep:
                break
    finally:
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)

    print("\nevery NIC must reach every other router's loopback")
    print(f"{'variant':<16} {'routers':>7} {'set':<18} {'result':<7} {'apply':>7} {'changes':>11}  others' loopbacks")
    for r in results:
        print(f"{r['variant']:<16} {r['routers']:>7} {r['set']:<18} {'ok' if r['ok'] else 'FAILED':<7} "
              f"{r.get('apply_s', 0):>6.0f}s {r.get('changes', ''):>11}  {r.get('others', '')}")
    sys.exit(0 if results and all(r["ok"] for r in results) else 1)


if __name__ == "__main__":
    main()
