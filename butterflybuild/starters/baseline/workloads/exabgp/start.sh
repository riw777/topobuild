#!/bin/sh
# The container's command: ExaBGP in the foreground. The named pipes are
# how exabgpcli talks to it; ExaBGP runs as user exabgp, so they are its.
mkdir -p /run/exabgp
for p in in out; do
  [ -p /run/exabgp/exabgp.$p ] || mkfifo -m 600 /run/exabgp/exabgp.$p
done
chown -R exabgp:exabgp /run/exabgp
exec exabgp /etc/exabgp/exabgp.conf
