import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
from contextlib import closing
from tempfile import TemporaryDirectory
from zipfile import ZipFile

if (os.name != "nt" or os.environ.get("GITHUB_ACTIONS") != "true"
        or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"):
    raise RuntimeError("Installer tests are limited to disposable GitHub-hosted runners")

version = os.environ["APP_VERSION"]
if not re.fullmatch(r"\d+\.\d+\.\d+(-beta\.\d+)?", version):
    raise RuntimeError("Unexpected package version")
stable = "-" not in version
name = f"DingDong-{version}-windows-x64"
setup, = Path("dist").glob("*Setup.exe")
portable, = Path("dist").glob("*.zip")
root, = Path("payload").glob("DingDong-*")
if (setup.name, portable.name, root.name) != (name + "-Setup.exe", name + ".zip", name):
    raise RuntimeError("Package names do not match the release")

temp = Path(os.environ["RUNNER_TEMP"])
target = Path(os.environ["LOCALAPPDATA"]) / "Programs" / "DingDong" if stable else temp / "DingDong Beta"
options = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]
if target.exists():
    raise RuntimeError("Unexpected existing install")
install = [setup, *options]
if not stable:
    install.extend([f"/DIR={target}", "/NOICONS"])
subprocess.run(install, check=True, timeout=150)
exe = target / "DingDong.exe"
if stable:
    # Exercise both first install and an in-place repair using the stable AppId.
    subprocess.run(install, check=True, timeout=150)
    subprocess.run(["pwsh", "-NoProfile", "-NonInteractive", "-Command", r"""
        $ErrorActionPreference = 'Stop'
        $path = Join-Path ([Environment]::GetFolderPath('Programs')) 'DingDong\DingDong.lnk'
        if (!(Test-Path -LiteralPath $path)) { throw 'Missing Start Menu shortcut' }
        $link = (New-Object -ComObject WScript.Shell).CreateShortcut($path)
        if ($link.TargetPath -ne $env:DD_INSTALL_EXE -or $link.Arguments -ne '--show') {
            throw 'Invalid Start Menu launch command'
        }
    """], env={**os.environ, "DD_INSTALL_EXE": str(exe)}, check=True, timeout=30)

files = [f for f in root.rglob("*") if f.is_file()]
with ZipFile(portable) as archive:
    for file in files:
        dest = target / file.relative_to(root)
        packed = archive.read(file.relative_to(root.parent).as_posix())
        if not dest.read_bytes() == file.read_bytes() == packed:
            raise RuntimeError(f"Mismatch {file}")
print(f"Verified {len(files)} installed files")
with TemporaryDirectory(dir=temp, prefix="DingDong installer ") as fixture:
    home = Path(fixture)
    profile = home / "test profile"
    env = {**os.environ, **{key: fixture for key in (
        "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "CODEX_HOME", "XDG_DATA_HOME")}}

    def run(*args, stdin=""):
        return subprocess.run([exe, "--profile", profile, *args], cwd=home, env=env,
                              input=stdin, capture_output=True, encoding="utf-8",
                              check=True, timeout=45).stdout

    protocol = "2025-06-18"
    messages = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": protocol, "capabilities": {},
                    "clientInfo": {"name": "installer-test", "version": "1"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
    ]
    replies = run("--mcp", stdin="".join(json.dumps(m) + "\n" for m in messages))
    init, listed = map(json.loads, replies.splitlines())
    if (init["result"]["serverInfo"] != {"name": "dingdong", "version": version}
            or init["result"]["protocolVersion"] != protocol
            or "dingdong_bridge" not in {tool["name"] for tool in listed["result"]["tools"]}
            or list(home.rglob("dingdong.sqlite3"))):
        raise RuntimeError("Installed MCP handshake failed or opened a database")
    json.loads(run("--discover-agents"))

    legacy = home / "legacy sample"
    legacy.mkdir()
    sample = {"id": "installer-sample", "type": "prompt", "content": "Sample 你好", "enabled": False}
    source = legacy / "resource-library.json"
    source.write_text(json.dumps([sample]), encoding="utf-8")
    database = profile / "dingdong.sqlite3"
    for _ in range(2):
        run("--import-legacy", legacy)
        with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
            rows = db.execute("SELECT id, body, enabled FROM items WHERE section='library'").fetchall()
            if rows != [(sample["id"], sample["content"], 0)]:
                raise RuntimeError("Repeated import changed the synthetic resource")
    if list(home.rglob("dingdong.sqlite3")) != [database]:
        raise RuntimeError("Profile isolation failed")
    subprocess.run([target / "unins000.exe", *options], check=True, timeout=150)
    if exe.exists() or not database.is_file() or json.loads(source.read_text(encoding="utf-8")) != [sample]:
        raise RuntimeError("Uninstall failed or modified data outside the installation")
    print("Verified installed MCP, discovery, two synthetic imports and uninstall")
for path in (setup, portable):
    line = f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}"
    path.with_name(path.name + ".sha256").write_bytes((line + "\n").encode("ascii"))
    print(line)
