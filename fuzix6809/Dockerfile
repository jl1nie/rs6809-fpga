FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends software-properties-common gpg gpg-agent ca-certificates build-essential bison flex byacc python3 git bc libfuse-dev && add-apt-repository -y ppa:tormodvolden/m6809 && apt-get install -y --no-install-recommends gcc6809 lwtools && rm -rf /var/lib/apt/lists/*
