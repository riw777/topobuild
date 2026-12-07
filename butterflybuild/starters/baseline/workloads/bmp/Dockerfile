# BMP collector: pmacct's pmbmpd, plus what butterflybuild's setup needs (ip)
# and a few tools. Build once:
#   docker build -t lab-bmp:1.8.0 mylab/workloads/bmp
FROM pmacct/pmbmpd:v1.8.0
RUN apt-get update \
 && apt-get install -y --no-install-recommends iproute2 iputils-ping tcpdump \
 && rm -rf /var/lib/apt/lists/*
