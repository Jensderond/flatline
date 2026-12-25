#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt: what is inside Flatline.app that others made, with their licences.

Run it after a change of dependencies or fonts. With --check it only says whether the file still fits.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
# The app, and the page of `flatline web` inside it.
PARTS = [("flatline", "aarch64-apple-darwin"), ("flatline-web", "wasm32-unknown-unknown")]
FONTS = ROOT / "crates/ui/fonts"
LINE = "=" * 80
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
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


def cargo(*arguments):
    return subprocess.run(["cargo", *arguments, "--locked"], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def in_the_program(known):
    """Without what only runs while building."""
    used = set()
    for package, target in PARTS:
        tree = cargo("tree", "-p", package, "--target", target, "-e", "normal,no-proc-macro", "--prefix", "none")
        used |= {tuple(line.split()[:2]) for line in tree.splitlines()}
    found = [known[name, version.removeprefix("v")] for name, version in used]
    return sorted((p for p in found if p["source"]), key=lambda p: (p["name"], p["version"]))


def texts(package):
    """Of a choice of licences the MIT one, plus whatever else has to go along."""
    folder = Path(package["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if re.match(r"(licen[sc]e|copying|notice)", f.name, re.I) and f.is_file())
    mit = [f for f in files if "MIT" in f.name.upper()]
    others = [f for f in files if re.search(r"third|unicode|httprouter|bsd-3", f.name, re.I)]
    chosen = mit or [f for f in files if f not in others]
    if not chosen:
        if "MIT" not in package["license"]:
            sys.exit(f"{package['name']}: no text for {package['license']}")
        # Published without one. Its authors are in its description.
        by = ", ".join(re.sub(r" <.*>", "", a) for a in package["authors"]) or f"the authors of {package['name']}"
        return [f"MIT License\n\nCopyright (c) {by}\n\n{MIT}"]
    return [f.read_text().strip() for f in [*chosen, *others]]


def main():
    known = {(p["name"], p["version"]): p for p in json.loads(cargo("metadata", "--format-version", "1"))["packages"]}
    everything = in_the_program(known)
    rune = [p for p in everything if p["source"].startswith("git+https://github.com/anomalyco/rune")]
    crates = [p for p in everything if p not in rune]
    home = Path(next(p for p in rune if p["name"] == "rune")["manifest_path"]).parents[2]
    unicode = next(p for p in known.values() if p["name"] == "unicode-ident")
    unicode = (Path(unicode["manifest_path"]).parent / "LICENSE-UNICODE").read_text()

    sections = [
        ("Sofia Sans (font)", (FONTS / "SofiaSans-OFL.txt").read_text()),
        ("Geist Mono (font)", (FONTS / "GeistMono-OFL.txt").read_text()),
        ("Rune, https://github.com/anomalyco/rune", (home / "LICENSE").read_text()),
        ("Inter (font, part of Rune)", (home / "crates/rune-text-fonts/assets/Inter-LICENSE.txt").read_text()),
        ("IBM Plex Mono (font, part of Rune)", (home / "crates/rune-text-fonts/assets/IBMPlexMono-LICENSE.txt").read_text()),
        ("Code from Skia and tiny-skia, in Rune", (home / "crates/rune-svg/LICENSE-BSD-3-CLAUSE").read_text()),
        ("Code from AccessKit and kurbo, in Rune", (home / "crates/rune-a11y/THIRD_PARTY_NOTICES.md").read_text() + "\n\n" + MIT),
        ("Tables from the Unicode Character Database, in Rune and regex-syntax", unicode),
        (
            "The standard library of Rust, https://www.rust-lang.org",
            "Copyright (c) The Rust Project Contributors\n\n" + MIT + "\n\nIts own parts have their notices in "
            "COPYRIGHT-library.html, which comes with\nevery version of Rust.",
        ),
    ]
    # Many crates have the very same text.
    same = {}
    for package in crates:
        for text in texts(package):
            same.setdefault(text, []).append(f"{package['name']} {package['version']}")
    sections += [(", ".join(names), text) for text, names in sorted(same.items(), key=lambda item: item[1])]

    out = [
        "Flatline contains the work of others: two fonts, the Rune framework and the Rust\n"
        "libraries below, each with its licence. This file doesn't give a licence for\n"
        "Flatline itself. scripts/licenses.py writes it."
    ]
    for title, text in sections:
        lines = "\n".join(line.rstrip() for line in text.strip().splitlines())
        out.append(f"{LINE}\n{title}\n{LINE}\n\n{lines}")
    result = "\n\n".join(out) + "\n"
    if "--check" in sys.argv:
        if not OUT.exists() or OUT.read_text() != result:
            sys.exit(f"{OUT.name} is out of date. Run scripts/licenses.py")
        return
    OUT.write_text(result)
    print(f"{OUT.name}: {len(sections)} texts, for {len(rune)} parts of Rune and {len(crates)} other libraries")


main()
