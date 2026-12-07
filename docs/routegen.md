# routegen

`routegen` writes a set of static routes in FRR's form, one per line, to
standard output. It is installed with labexec (`cargo install --path core`
puts both in `~/.cargo/bin`) and works on its own: the output can go into
any FRR config. In a lab, a route file in `routes/` can be given to
workloads (see [butterflybuild.md](butterflybuild.md#static-routes-on-workloads)).

    routegen START [--count N] [--next-hop NH] [--tag T] [--no-header]

The routes are N prefixes in a row starting at START, all as long as
START:

    $ routegen 10.100.0.0/24 --count 3
    ! routegen 10.100.0.0/24 --count 3
    ip route 10.100.0.0/24 blackhole
    ip route 10.100.1.0/24 blackhole
    ip route 10.100.2.0/24 blackhole

| Option | Default | Meaning |
|--------|---------|---------|
| `START` | required | first prefix, IPv4 or IPv6 (`10.100.0.0/24`, `3fff:f00::/48`); host bits must be zero, as FRR writes it |
| `-c`, `--count` | 1 | how many prefixes |
| `-n`, `--next-hop` | `blackhole` | `blackhole` (or `Null0`), `reject`, an IP address, or an interface name. IPv4 routes may have an IPv6 next hop |
| `-t`, `--tag` | none | route tag (`tag T`), for matching the routes in route-maps, e.g. when redistributing them |
| `--no-header` | | leave out the first line, a comment recording the command |

The family comes from START (`ip route` or `ipv6 route`). For several
ranges, lengths or both families, run it again and append:

    routegen 10.100.0.0/24 --count 1000 > routes/customers.conf
    routegen 3fff:f00::/48 --count 1000 --no-header >> routes/customers.conf

It refuses a START with host bits set, a count that runs past the end of
the address space, and an IPv4 next hop for IPv6 routes.

Static routes in a config are read when FRR starts; a few thousand load
in a moment. For very large or changing route sets, a BGP speaker on a
workload suits better: the `exabgp` workload kind ([butterflybuild.md](butterflybuild.md#changing-routes-at-runtime-exabgp)).
