"""Rebuild the bundled Windows license index from this workspace's locked runtime dependencies."""
from pathlib import Path
import gzip
import json
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-msvc"

def cargo(*args):
    return subprocess.check_output(["cargo", *args], cwd=ROOT, encoding="utf-8")

def license_files(manifest):
    root = Path(manifest["manifest_path"]).parent
    chosen = set()
    if manifest.get("license_file"):
        chosen.add(root / manifest["license_file"])
    for folder in (root, root/"licenses", root/"LICENSES"):
        if folder.is_dir():
            for path in folder.iterdir():
                if path.is_file() and (folder != root or re.match(r"(?i)^(license|licence|unlicense|copying|copyright|notice)([-._]|$)", path.name)):
                    chosen.add(path)
    texts = []
    for path in sorted(chosen):
        if not path.is_file() or path.stat().st_size > 1_500_000:
            continue
        try:
            raw = path.read_text(encoding="utf-8-sig").strip()
        except UnicodeDecodeError:
            continue
        if raw and raw not in texts:
            texts.append(raw)
    return texts

def main():
    metadata = json.loads(cargo("metadata","--locked","--offline","--format-version","1","--filter-platform",TARGET))
    packages = {p["id"]:p for p in metadata["packages"]}
    graph = {node["id"]:node for node in metadata["resolve"]["nodes"]}
    pending = [metadata["resolve"]["root"]]
    seen = set()
    while pending:
        package = pending.pop()
        if package in seen:
            continue
        seen.add(package)
        for dep in graph[package]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                pending.append(dep["pkg"])
    texts = []
    indexes = {}
    entries = []
    def entry(name, version, license_id, notices):
        refs = []
        for notice in notices:
            if notice not in indexes:
                indexes[notice] = len(texts)
                texts.append(notice)
            refs.append(indexes[notice])
        entries.append([name, version, license_id or "", refs])
    for manifest in sorted((packages[k] for k in seen), key=lambda p:(p["name"].lower(),p["version"])):
        entry(manifest["name"],manifest["version"],manifest.get("license"),license_files(manifest))
    entry("selection-hook","d8ac605db1b0","MIT",[(ROOT/"assets/licenses/selection-hook.txt").read_text(encoding="utf8").strip()])
    entries.sort(key=lambda v:(v[0].lower(),v[1]))
    raw = json.dumps([entries,texts], ensure_ascii=False, separators=(",",":")).encode("utf8")
    with (ROOT/"assets/licenses/windows.json.gz").open("wb") as dst:
        with gzip.GzipFile(fileobj=dst,filename="",mode="wb",mtime=0) as output: output.write(raw)
    print(f"{len(entries)} packages, {len(texts)} distinct notices")

if __name__=="__main__":
    main()
