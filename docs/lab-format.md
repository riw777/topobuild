# Lab format

A lab is one self-contained folder. It holds the base configuration
templates for the routers, and the build writes everything it generates
into the same folder. The whole lab can be moved, copied, or shared as a
unit, and the scripts never need changing to configure routers
differently (including doing things wrong on purpose).

## Layout

    my-lab/
      README.md            optional, your notes; the build ignores it
      templates/           your files (required, see below)
        leaf.conf.j2
        spine.conf.j2
        plane.conf.j2
        daemons
        vtysh.conf
      build/               generated; owned by the build
        topology.clab.yaml
        configs/<router>/frr.conf
        clab-my-lab/       containerlab's own output

Anything else in the lab folder (notes, test scripts, later routing or
workload files) is left alone.

## The lab name

The folder name is the lab name, and is also used as the containerlab lab
name.

- Required: letters, digits, `-` and `_` only. The build refuses other names.
- Suggested: keep it short. containerlab names each container
  `clab-<lab>-<router>`, so a long lab name makes every container name long
  and harder to read in `docker ps` and containerlab output.

## Required files in templates/

All five must be present. The build stops with an error if any is missing;
there is no fallback to defaults or another lab.

| File            | Used for                                        |
|-----------------|-------------------------------------------------|
| `leaf.conf.j2`  | frr.conf template for every leaf router         |
| `spine.conf.j2` | frr.conf template for every spine router        |
| `plane.conf.j2` | frr.conf template for every plane (`fa`) router |
| `daemons`       | FRR daemons file, the same for all routers      |
| `vtysh.conf`    | vtysh.conf, the same for all routers            |

`.j2` files are minijinja (Jinja-style) templates. `daemons` and
`vtysh.conf` are copied as they are.

## build/

The build owns `build/` and may delete and recreate it on every run. Don't
keep anything you want in it. To throw a build away, delete `build/`.
If the lab is kept in git, ignore `build/`.

## Building

    topobuild path/to/my-lab --pods 4

## Template variables

To be documented in stage 1c.
