"""Smoke test the legacy MCP path in the actual mounted disk image."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

launcher = Path(sys.argv[1]) / "Contents/MCP/bundle/bin/dingdong_mcp"
version = os.environ["APP_VERSION"]
protocol = "2025-06-18"
requests = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize",
     "params": {"protocolVersion": protocol, "capabilities": {},
                "clientInfo": {"name": "migration-test", "version": "1"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
]
messages = "".join(json.dumps(request) + "\n" for request in requests)

with tempfile.TemporaryDirectory(prefix="DingDong MCP ") as tmp:
    home = Path(tmp)
    profile = home / "test profile"
    env = {"HOME": tmp, "TMPDIR": tmp, "PATH": "/usr/bin:/bin",
           "XDG_CONFIG_HOME": str(home / "config"), "XDG_DATA_HOME": str(home / "data"),
           "CODEX_HOME": str(home / "codex")}
    for args in ([], ["--profile", profile, "--mcp-server"]):
        proc = subprocess.run([launcher, *args], input=messages, capture_output=True,
                              encoding="utf-8", env=env, cwd=tmp, check=True, timeout=30)
        init, listed = map(json.loads, proc.stdout.splitlines())
        if (init["id"] != 1 or init["result"]["protocolVersion"] != protocol
                or init["result"]["serverInfo"] != {"name": "dingdong", "version": version}
                or listed["id"] != 2 or "dingdong_bridge" not in
                {t["name"] for t in listed["result"]["tools"]}):
            raise RuntimeError("Unexpected DingDong MCP handshake")
    if list(home.rglob("dingdong.sqlite3")):
        raise RuntimeError("MCP initialization unexpectedly opened a profile")
    discovery = subprocess.run([launcher, "--profile", profile, "--discover-agents"],
                               input="", capture_output=True, encoding="utf-8",
                               env=env, cwd=tmp, check=True, timeout=45)
    json.loads(discovery.stdout)
    print("Legacy MCP path, initialize, tools/list and explicit arguments verified")
