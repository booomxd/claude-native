"""Prints the licences of everything that is compiled into the program."""

import json
import re
import subprocess
from pathlib import Path

NAME = re.compile(r"(licen[cs]e|copying|notice|unlicense|ofl|ufl)\b", re.I)
command = "cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc"
data = json.loads(subprocess.run(command.split(), check=True, capture_output=True).stdout)
used = {node["id"] for node in data["resolve"]["nodes"]}

texts = {}
print("Nimblet contains the following software and fonts.\n")
for package in sorted(data["packages"], key=lambda p: p["name"]):
    if package["id"] not in used or not package["source"]:
        continue
    name = f"{package['name']} {package['version']}"
    print(f"{name}: {package['license']}, {package['repository']}")
    if package["authors"]:
        print(f"    by {', '.join(re.sub(r' *<.*?>', '', a) for a in package['authors'])}")
    folder = Path(package["manifest_path"]).parent
    files = [f for f in folder.rglob("*") if NAME.search(f.stem) and f.suffix in ("", ".txt", ".md")]
    # A crate in a larger repository can have its licence at the top of that.
    if folder.parent.name == "crates":
        files += [f for f in folder.parent.parent.iterdir() if NAME.match(f.stem)]
    for file in files:
        if file.is_file():
            texts.setdefault(file.read_text("utf-8", "replace").strip(), []).append(name)

mit = (Path(__file__).parent.parent / "LICENSE").read_text("utf-8")
texts.setdefault(mit[mit.index("Permission is hereby granted") :].strip(), []).append(
    "every package above that is under the MIT licence and has no text of its own below"
)
for text, names in texts.items():
    print(f"\n{'=' * 80}\n{', '.join(dict.fromkeys(names))}\n{'=' * 80}\n\n{text}")
