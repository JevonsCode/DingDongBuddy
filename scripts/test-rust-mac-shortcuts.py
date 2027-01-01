"""Check the mounted app and migrate synthetic Flutter shortcuts without GUI access."""
from contextlib import closing
import json
import os
from pathlib import Path
import plistlib
import sqlite3
import subprocess
import sys
import tempfile


GLOBAL = "dingdong.shortcut.openClipboard"
WORKSPACES = "dingdong.shortcut.workspaces"
UNKNOWN = "dingdong.unknown.test"


def verify_bundle(app):
    contents = app / "Contents"
    with (contents / "Info.plist").open("rb") as f:
        info = plistlib.load(f)
    stable = os.environ["APP_VERSION"] == "2.0.0"
    expected = {
        "CFBundleIdentifier": "com.dingdongbuddy.app" if stable else "com.dingdongbuddy.beta",
        "CFBundleDisplayName": "DingDong" if stable else "DingDong Beta",
        "CFBundleShortVersionString": "2.0.0",
        "CFBundleVersion": os.environ["APP_BUILD"],
        "CFBundleExecutable": "DingDong",
        "CFBundleIconFile": "AppIcon.icns",
    }
    for key, value in expected.items():
        if info.get(key) != value:
            raise RuntimeError(f"Mounted bundle has unexpected {key}")
    for name in ("AppIcon.icns", "Licenses/DingDong.txt", "Licenses/lucide.txt",
                 "Licenses/selection-hook.txt"):
        if not (contents / "Resources" / name).stat().st_size:
            raise RuntimeError(f"Empty resource: {name}")
    return contents / "MacOS" / "DingDong"


def check_import(binary, root, destination, source, expected):
    legacy = root / "Flutter preferences"
    legacy.mkdir(exist_ok=True)
    path = legacy / "shared_preferences.json"
    data = json.dumps({**{k: json.dumps(v) for k, v in source.items()}, UNKNOWN: "ignored"}).encode()
    path.write_bytes(data)
    profile = root / destination
    env = {"HOME": str(root), "TMPDIR": str(root), "PATH": "/usr/bin:/bin",
           "XDG_CONFIG_HOME": str(root / "config"), "XDG_DATA_HOME": str(root / "data"),
           "CODEX_HOME": str(root / "codex")}
    subprocess.run([binary, "--profile", profile, "--import-legacy", legacy],
                   env=env, cwd=root, check=True, stdin=subprocess.DEVNULL, timeout=30)
    if path.read_bytes() != data:
        raise RuntimeError("Import modified the original preferences")
    uri = (profile / "dingdong.sqlite3").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        rows = db.execute("SELECT key, value FROM settings WHERE key IN (?, ?, ?)",
                          (GLOBAL, WORKSPACES, UNKNOWN))
        result = {key: json.loads(value) for key, value in rows}
    if result != expected:
        raise RuntimeError(f"Unexpected imported shortcuts for {destination}: {result}")


def main():
    binary = verify_bundle(Path(sys.argv[1]).resolve(strict=True))
    command_v = dict(key="V", primary=True, secondary=False, shift=True, alt=False)
    defaults = {
        name: dict(key=key, primary=False, secondary=False, shift=False, alt=False,
                   automaticModifier=True)
        for name, key in zip(("today", "library", "clipboard"), "QWE")
    }
    original = {GLOBAL: command_v, WORKSPACES: defaults}
    # Mac reserves Command+digits for clipboard history. Explicit Control+digits
    # are valid custom bindings, and must survive another import.
    control_one = dict(defaults["today"], key="1", secondary=True, automaticModifier=False)
    custom = {GLOBAL: dict(command_v, primary=False, secondary=True),
              WORKSPACES: dict(defaults, today=control_one)}
    reserved = {GLOBAL: command_v,
                WORKSPACES: dict(defaults, today=dict(control_one, primary=True, secondary=False))}
    with tempfile.TemporaryDirectory(prefix="DingDong shortcuts ") as tmp:
        root = Path(tmp).resolve(strict=True)
        check_import(binary, root, "defaults", original, original)
        check_import(binary, root, "custom", custom, custom)
        check_import(binary, root, "custom", original, custom)
        check_import(binary, root, "reserved", reserved, {GLOBAL: command_v})
    print("Mounted bundle, shortcut migration, Mac digit reservation and reimport verified")


if __name__ == "__main__":
    main()
