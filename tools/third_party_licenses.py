"""Writes THIRD_PARTY_LICENSES.txt from the sources of everything that ends up in the DLL.

Run it again after a change in Cargo.lock:  python tools/third_party_licenses.py
"""
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-msvc"
RULE = "=" * 80


def cargo(*args):
    return subprocess.run(["cargo", *args], cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout


def read(path):
    return path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()


def between(text, start, end):
    return text[text.index(start):text.index(end) + len(end)].strip()


used = set(cargo("tree", "-e", "normal", "--target", TARGET, "--prefix", "none", "-f", "{p}").split("\n"))
used = {tuple(line.split()[:2]) for line in used if line}
crates = {}
for p in json.loads(cargo("metadata", "--format-version", "1", "--locked"))["packages"]:
    if (p["name"], "v" + p["version"]) in used and p["name"] != "boss_route":
        crates[p["name"], p["version"]] = (Path(p["manifest_path"]).parent, p["license"] or "MIT", p["repository"] or "")

# Text of a licence -> the crates that come with it. MIT is taken where there is a choice.
texts = {}
for (name, version), (folder, licence, url) in sorted(crates.items()):
    files = sorted(f for f in folder.iterdir() if re.match(r"(?i)(licen[sc]e|unlicense|copying|copyright|notice)", f.name) and f.is_file())
    chosen = [f for f in files if "mit" in f.name.lower()] or [f for f in files if "apache" not in f.name.lower()] or files
    if not chosen:
        raise SystemExit(f"no licence text for {name} {version} ({licence}) in {folder}")
    chosen += [f for f in files if "unicode" in f.name.lower() and f not in chosen]
    for f in chosen:
        texts.setdefault(read(f), []).append(f"{name} {version} ({licence}) {url}")

folder = {name: path for (name, _), (path, *_) in crates.items()}
imgui = folder["imgui-sys"] / "third-party/imgui-master/imgui"
MIT = read(ROOT / "LICENSE").split("\n\n", 2)[2]
stb = read(imgui / "imstb_truetype.h")
bundled = [
    ("Dear ImGui, part of imgui-sys", read(imgui / "LICENSE.txt")),
    ("stb_truetype, stb_rect_pack and stb_textedit by Sean Barrett, part of Dear ImGui",
     between(stb, "ALTERNATIVE A - MIT License", "SOFTWARE.")),
    ("ProggyClean.ttf, part of Dear ImGui (MIT)", "Copyright (c) 2004, 2005 Tristan Grimmer\n\n" + MIT),
    ("MinHook and Hacker Disassembler Engine, part of hudhook", read(folder["hudhook"] / "vendor/minhook/LICENSE.txt")),
    ("Open Sans, the font of the overlay", read(ROOT / "assets/OpenSans-OFL.txt")),
    ("EROverlay by Soar Qin, source of the boss flags (MIT)",
     "Copyright (c) 2023-2025 Soar Qin\nhttps://github.com/soarqin/EROverlay\n\n" + MIT),
]

out = ["Boss Route contains the software and data below. Boss Route itself is under the MIT licence in LICENSE."]
out += [f"{RULE}\n{title}\n{RULE}\n\n{text}" for title, text in bundled]
out += [f"{RULE}\n" + "\n".join(sorted(users)) + f"\n{RULE}\n\n{text}" for text, users in texts.items()]
(ROOT / "THIRD_PARTY_LICENSES.txt").write_text("\n\n".join(out) + "\n", encoding="utf-8", newline="\n")
print(f"{len(crates)} crates, {len(texts)} different texts")
