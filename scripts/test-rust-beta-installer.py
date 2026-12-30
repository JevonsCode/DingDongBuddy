import hashlib
import os
from pathlib import Path
import subprocess
from zipfile import ZipFile

if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
    raise RuntimeError("Installer tests are limited to disposable GitHub-hosted runners")

setup, = Path("dist").glob("*Setup.exe")
portable, = Path("dist").glob("*.zip")
target = Path(os.environ["RUNNER_TEMP"]) / "DingDong Beta"
options = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]
if target.exists():
    raise RuntimeError("Unexpected existing install")
subprocess.run([setup, *options, f"/DIR={target}", "/NOICONS"], check=True, timeout=150)
root, = Path("payload").glob("DingDong-*")
files = [f for f in root.rglob("*") if f.is_file()]
with ZipFile(portable) as archive:
    for file in files:
        dest = target / file.relative_to(root)
        packed = archive.read(file.relative_to(root.parent).as_posix())
        if not dest.read_bytes() == file.read_bytes() == packed:
            raise RuntimeError(f"Mismatch {file}")
print(f"Verified {len(files)} installed files")
profile = Path(os.environ["RUNNER_TEMP"]) / "profile"
subprocess.run([target / "DingDong.exe", "--profile", profile, "--discover-agents"],
               check=True, timeout=45, stdout=subprocess.DEVNULL)
subprocess.run([target / "unins000.exe", *options], check=True, timeout=150)
if (target / "DingDong.exe").exists():
    raise RuntimeError("Uninstall failed")
for path in (setup, portable):
    line = f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}"
    path.with_name(path.name + ".sha256").write_bytes((line + "\n").encode("ascii"))
    print(line)
