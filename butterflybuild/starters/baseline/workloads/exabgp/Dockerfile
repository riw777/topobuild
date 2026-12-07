# Image for the exabgp workload kind: Ubuntu with ExaBGP and the tools a
# host needs (iproute2 for setup.sh). Build it once on the lab host:
#   docker build -t lab-exabgp:24.04 workloads/exabgp
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      iproute2 iputils-ping traceroute iperf3 tcpdump exabgp \
 && rm -rf /var/lib/apt/lists/*
