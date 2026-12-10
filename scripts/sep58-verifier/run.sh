#!/bin/sh
set -eu
# Runs a command in the SEP-58 verifier image (the Dockerfile beside this script), from the repository root.
# Needs only docker on the host:
#   scripts/sep58-verifier/run.sh <work directory> <command> [arguments]
#   scripts/sep58-verifier/run.sh ~/sep58-work scripts/sep58-verify.sh
# The work directory is mounted at its own path and holds the plugin's files, so that the build containers the
# plugin starts through the host's docker socket see them. The container runs as UID 1000, the user of the build
# image, and the repository is mounted read-only at /repo.
# The work directory must be empty or new. Run this as root, which gives the work directory to UID 1000, or as UID 1000.
# After building the image, it prints the installed versions of the packages that the Dockerfile adds.
# The container gets the host's docker socket, which is control of the host: run this on a disposable machine.
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
mkdir -p "$1"
work=$(cd "$1" && pwd)
shift
if [ -n "$(ls -A "$work")" ]; then
  echo "$work is not empty: give an empty or new work directory." >&2
  exit 1
fi
if [ "$(id -u)" = 0 ]; then
  chown 1000:1000 "$work"
elif [ "$(id -u)" != 1000 ]; then
  echo "Run as root or as UID 1000: the verifier and the build image run as UID 1000 and must own $work." >&2
  exit 1
fi
docker build -t etesia-sep58-verifier "$here"
docker run --rm --entrypoint dpkg-query etesia-sep58-verifier -W build-essential cmake curl docker-cli git
gid=$(docker run --rm -v /var/run/docker.sock:/var/run/docker.sock --entrypoint stat etesia-sep58-verifier \
  -c %g /var/run/docker.sock)
docker run --rm --group-add "$gid" -v /var/run/docker.sock:/var/run/docker.sock \
  -v "$work:$work" -e "STELLAR_DATA_HOME=$work/data" \
  -v "$repo:/repo:ro" -w /repo etesia-sep58-verifier "$@"
