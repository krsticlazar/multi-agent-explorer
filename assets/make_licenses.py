"""Writes assets/rust-licenses.txt: the Rust libraries in the Windows exe and their license texts.

Run it from the repository root after any change in Cargo.lock: python assets/make_licenses.py
The first block has one library per line (name, version, license, link; tab-separated).
"""

import json
import re
import subprocess
import urllib.request
from pathlib import Path

TARGET = "x86_64-pc-windows-msvc"
GITHUB = "https://raw.githubusercontent.com/"
# Crates published without their license file.
MISSING = {
    "accesskit": "AccessKit/accesskit/main/LICENSE-MIT",
    "clipboard-win": "DoumanAsh/clipboard-win/master/LICENSE",
    "profiling": "aclysma/profiling/master/LICENSE-MIT",
}
EGUI = "emilk/egui/{version}/LICENSE-MIT"


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, encoding="utf-8").stdout


def fetch(path):
    with urllib.request.urlopen(GITHUB + path, timeout=30) as response:
        return response.read().decode("utf-8")


def license_files(folder, license):
    """All files when every license applies, otherwise only the shortest choice."""
    pattern = r"(?i)(licen[cs]e|copying|unlicense|notice)"
    files = sorted(f for f in folder.iterdir() if f.is_file() and re.match(pattern, f.name))
    if " AND " in license:
        return files
    for choice in ("MIT", "BSD", "ZLIB", "APACHE"):
        chosen = [f for f in files if choice in f.name.upper()]
        if chosen:
            return chosen + [f for f in files if f.name.upper().startswith("NOTICE")]
    return files


def texts(package):
    name, version = package["name"], package["version"]
    folder = Path(package["manifest_path"]).parent
    found = [f.read_text("utf-8") for f in license_files(folder, package["license"])]
    if name == "zstd-sys":
        found.append((folder / "zstd/LICENSE").read_text("utf-8"))
    if name == "epaint_default_fonts":
        found += [f.read_text("utf-8") for f in sorted((folder / "fonts").glob("*.txt"))]
    if name in MISSING:
        found.append(fetch(MISSING[name]))
    elif "github.com/emilk/egui" in (package["repository"] or ""):
        found.append(fetch(EGUI.format(version=version)))
    assert found, f"no license text for {name} {version}: add it to MISSING"
    return found


tree = run("cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--target", TARGET,
           "--prefix", "none", "-f", "{p}")
shipped = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
metadata = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked",
                          "--filter-platform", TARGET))

rows, groups = [], {}


def add(name, version, license, link, found):
    assert link.startswith("https://"), (name, link)
    rows.append("\t".join((name, version, license, link)))
    for text in found:
        text = "\n".join(line.rstrip() for line in text.lstrip("\ufeff").splitlines()).strip("\n")
        groups.setdefault(" ".join(text.split()), (text, []))[1].append(name)


rust = run("rustc", "--version").split()[1]
add("Rust standard library", rust, "MIT OR Apache-2.0", "https://github.com/rust-lang/rust",
    [fetch(f"rust-lang/rust/{rust}/LICENSE-MIT")])
for package in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
    if package["name"] != "max" and (package["name"], "v" + package["version"]) in shipped:
        link = package["repository"] or f"https://crates.io/crates/{package['name']}"
        add(package["name"], package["version"], package["license"],
            link.replace("http://", "https://"), texts(package))

blocks = ["\n".join(rows)]
for text, names in groups.values():
    blocks.append(f"{', '.join(dict.fromkeys(names))}\n\n{text}")
output = ("\n\n" + "=" * 40 + "\n\n").join(blocks) + "\n"
Path("assets/rust-licenses.txt").write_text(output, "utf-8", newline="\n")
print(f"{len(rows)} libraries, {len(groups)} license texts, {len(output) // 1024} KB")
