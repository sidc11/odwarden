#!/usr/bin/env bash
# Installs a wheel in clean containers and uses it as a new user would:
#
#   packaging/test.sh <wheel>
#
# Needs podman or docker. The containers have no Rust, no Odoo and no settings,
# and no network while the program runs.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
wheel="$(realpath "$1")"
engine="$(command -v podman || command -v docker)"
case "$wheel" in
*aarch64*) platform=linux/arm64 ;;
*) platform=linux/amd64 ;;
esac

# Debian with uv, and an old distribution (glibc 2.28) with pip.
test_in() {
  local image="$1" setup="$2" tag
  tag="odwarden-test:$(echo "$image $platform" | tr -c 'a-z0-9\n' '-')"
  printf 'FROM %s\nRUN %s\n' "$image" "$setup" |
    "$engine" build -q --platform "$platform" -t "$tag" - >/dev/null
  "$engine" run --rm --network none --platform "$platform" \
    -v "$wheel:/package/$(basename "$wheel"):ro,z" -v "$here/smoke.sh:/smoke.sh:ro,z" \
    "$tag" bash /smoke.sh "/package/$(basename "$wheel")"
  echo "PASSED: $image $platform"
}

pids=()
test_in ghcr.io/astral-sh/uv:python3.13-bookworm-slim \
  'apt-get -qq update && apt-get -qq install -y git >/dev/null' &
pids+=($!)
test_in docker.io/library/almalinux:8 'dnf -q -y install git python39-pip' &
pids+=($!)
result=0
for pid in "${pids[@]}"; do wait "$pid" || result=1; done
exit "$result"
