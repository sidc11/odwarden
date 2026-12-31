#!/usr/bin/env bash
# Builds the Linux package for one processor:
#
#   packaging/build.sh [x86_64|aarch64] [folder]
#
# The result is a wheel and an archive with only the program, by default in
# target/package. Needs Rust and uv. Zig is the C compiler and linker, so that the
# program also runs on old distributions (glibc 2.17), wherever it is built.
set -euo pipefail
cd "$(dirname "$0")/.."

MATURIN=1.17.3
ZIG=0.17.1

arch="${1:-$(uname -m)}"
out="$(realpath -m "${2:-target/package}")"
case "$arch" in
x86_64 | aarch64) ;;
*) echo "Only x86_64 and aarch64 are supported, not $arch" >&2 && exit 2 ;;
esac
target="$arch-unknown-linux-gnu"

packaging/licences.py --check
rustup target add "$target" >/dev/null 2>&1 || true
mkdir -p "$out"
uvx --from "maturin==$MATURIN" --with "ziglang==$ZIG" maturin build \
  --release --locked --zig --target "$target" --compatibility manylinux2014 --out "$out"

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
name="odwarden-$version-linux-$arch"
folder="$(mktemp -d)"
trap 'rm -r "$folder"' EXIT
mkdir -p "$folder/$name/rulepacks/odoo-20"
# The program from the wheel, so that both files hold exactly the same.
uv run --no-project python - "$out/odwarden-$version-"*"_$arch.whl" "$folder/$name/odwarden" <<'PYTHON'
import sys, zipfile
wheel, program = sys.argv[1:]
with zipfile.ZipFile(wheel) as files:
    (name,) = [n for n in files.namelist() if n.endswith(".data/scripts/odwarden")]
    open(program, "wb").write(files.read(name))
PYTHON
chmod 755 "$folder/$name/odwarden"
cp LICENSE NOTICE THIRD-PARTY.txt README.md "$folder/$name/"
cp rulepacks/odoo-20/LICENSE rulepacks/odoo-20/COPYRIGHT "$folder/$name/rulepacks/odoo-20/"
tar -C "$folder" --owner=0 --group=0 --numeric-owner -czf "$out/$name.tar.gz" "$name"
ls -l "$out"
