"""Writes THIRD_PARTY_LICENSES.txt: the licence texts of every crate that ends up in mu.exe.

Run from the repository root after changing dependencies: python tools/third-party-licenses.py
"""
import collections
import json
import pathlib
import re
import subprocess

TARGET = "x86_64-pc-windows-msvc"
NAMES = re.compile(r"(licen[sc]e|copying|notice|unlicense|copyright)", re.I)
SOURCE = {".rs", ".toml", ".py", ".json", ".html", ".sh", ".js"}

meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET],
    check=True, capture_output=True).stdout)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
seen, todo = set(), [meta["resolve"]["root"]]
while todo:
    node = todo.pop()
    if node in seen:
        continue
    seen.add(node)
    todo += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
seen.discard(meta["resolve"]["root"])

# For crates that say "MIT" and ship no text.
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""

texts, bare, bare_mit = collections.defaultdict(list), [], []
for p in sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"])):
    name = f'{p["name"]} {p["version"]} ({p["license"] or "see text"})'
    folder = pathlib.Path(p["manifest_path"]).parent
    files = {f for f in folder.iterdir() if f.is_file() and NAMES.search(f.name) and f.suffix.lower() not in SOURCE}
    if p["license_file"]:
        files.add((folder / p["license_file"]).resolve())
    found = {f.read_text("utf-8", "replace").replace("\r\n", "\n").strip() for f in files if f.is_file()}
    for text in sorted(found):
        texts[text].append(name)
    if not found:
        authors = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p["authors"])
        license = p["license"] or ""
        assert "Apache-2.0" in license or license == "MIT", f"{name}: find its licence text by hand"
        (bare if "Apache-2.0" in license else bare_mit).append(f'{name}{", by " + authors if authors else ""}, {p["repository"] or "https://crates.io/crates/" + p["name"]}')

out = ["Licences of the Rust crates in mu.exe. Made by tools/third-party-licenses.py; see also THIRD_PARTY_NOTICES.md.", ""]
for text, names in sorted(texts.items(), key=lambda t: t[1][0]):
    out += ["=" * 100, *names, "-" * 100, text, ""]
if bare:
    out += ["=" * 100, "These crates ship no licence text. mu uses them under the Apache License 2.0, whose text is above:", *bare, ""]
if bare_mit:
    out += ["=" * 100, "These crates ship no licence text and are under the MIT License, copyright of their authors:", *bare_mit, "-" * 100, MIT, ""]
pathlib.Path("THIRD_PARTY_LICENSES.txt").write_text("\n".join(out), "utf-8", newline="\n")
print(len(seen), "crates,", len(texts), "texts,", len(bare) + len(bare_mit), "without a text")
