import hashlib
import os
from pathlib import Path
import subprocess

setup, = Path("dist").glob("*Setup.exe")
target = Path(os.environ["LOCALAPPDATA"]) / "Programs" / "DingDong Beta"
options = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]
if target.exists():
    raise RuntimeError("Unexpected existing install")
subprocess.run([setup, *options], check=True, timeout=150)
root, = Path("payload").glob("DingDong-*")
files = [f for f in root.rglob("*") if f.is_file()]
for file in files:
    dest = target / file.relative_to(root)
    if dest.read_bytes() != file.read_bytes():
        raise RuntimeError(f"Mismatch {file}")
print(f"Verified {len(files)} installed files")
profile = Path(os.environ["RUNNER_TEMP"]) / "profile"
subprocess.run([target / "DingDong.exe", "--profile", profile, "--discover-agents"],
               check=True, timeout=45, stdout=subprocess.DEVNULL)
subprocess.run([target / "unins000.exe", *options], check=True, timeout=150)
if (target / "DingDong.exe").exists():
    raise RuntimeError("Uninstall failed")
print(hashlib.sha256(setup.read_bytes()).hexdigest())
