#!/usr/bin/env python3
"""Writes THIRD-PARTY.txt: the licences of all Rust libraries in the program.

  packaging/licences.py            write the file
  packaging/licences.py --check    fail when the file does not fit Cargo.lock

Only libraries for Linux that become part of the program or make it are listed.
"""

import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FILE = ROOT / "THIRD-PARTY.txt"
TARGETS = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"]
LICENCE = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense)", re.I)
LINE = "=" * 80
MIT = """\
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def libraries():
    """All packages that a normal build uses, without those for tests."""
    found = {}
    for target in TARGETS:
        command = ["cargo", "metadata", "--format-version=1", "--locked"]
        command += ["--filter-platform", target]
        data = json.loads(subprocess.check_output(command, cwd=ROOT))
        packages = {package["id"]: package for package in data["packages"]}
        nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
        todo, seen = [data["resolve"]["root"]], set()
        while todo:
            current = todo.pop()
            if current in seen:
                continue
            seen.add(current)
            for dependency in nodes[current]["deps"]:
                if any(kind["kind"] != "dev" for kind in dependency["dep_kinds"]):
                    todo.append(dependency["pkg"])
        seen.discard(data["resolve"]["root"])
        for identity in seen:
            package = packages[identity]
            found[(package["name"], package["version"])] = package
    return [found[key] for key in sorted(found)]


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    files = [path for path in folder.iterdir() if path.is_file() and LICENCE.match(path.name)]
    named = package.get("license_file")
    if named and (folder / named).is_file():
        files.append(folder / named)
    for path in sorted(set(path.resolve() for path in files)):
        yield "\n".join(
            line.rstrip() for line in path.read_text("utf-8", "replace").strip().splitlines()
        )


def main():
    packages = libraries()
    title = lambda package: f"{package['name']} {package['version']}"
    # The same text is printed once, with everything that uses it.
    users, without = {}, []
    for package in packages:
        own = list(texts(package))
        for text in own:
            users.setdefault(text, []).append(title(package))
        if not own:
            without.append(package)
    out = [
        "The odwarden program contains these Rust libraries. Each one is used under the",
        "licence that is named here; the texts are below. The Rust standard library is",
        "included too (https://github.com/rust-lang/rust, MIT OR Apache-2.0).",
        "",
    ]
    for package in packages:
        licence = package["license"] or "see the text below"
        out.append(f"{title(package)}: {licence}, {package['repository'] or 'crates.io'}")
    if without:
        out += ["", LINE, "Libraries that name the MIT licence, but come without its text", LINE, ""]
        for package in without:
            if "MIT" not in package["license"]:
                sys.exit(f"{title(package)} needs the text of {package['license']}")
            authors = ", ".join(re.sub(r"\s*<.*?>", "", name) for name in package["authors"])
            out.append(f"{title(package)}: Copyright (c) {authors or 'its authors'}")
        out += ["", MIT]
    for text, names in sorted(users.items(), key=lambda item: item[1]):
        out += ["", LINE, *names, LINE, "", text]
    result = "\n".join(out) + "\n"
    if "--check" in sys.argv[1:]:
        if not FILE.exists() or FILE.read_text("utf-8") != result:
            sys.exit("THIRD-PARTY.txt is out of date: run packaging/licences.py")
    else:
        FILE.write_text(result, "utf-8")
        print(f"{len(packages)} libraries, {len(users)} texts, {len(without)} without a text")


main()
