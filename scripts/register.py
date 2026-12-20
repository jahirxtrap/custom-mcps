"""Register every server in this workspace with Claude Code at user scope."""
from __future__ import annotations

import os
import shutil
import subprocess
import sys
import sysconfig
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLAUDE = shutil.which("claude") or "claude"
VENV = str(ROOT / ".venv")
SCRIPTS = sysconfig.get_path("scripts", scheme="venv", vars={"base": VENV, "platbase": VENV})


RELEASE = ROOT / "target" / "release"


def entry_points() -> list[str]:
    names: list[str] = []
    for pyproject in sorted(ROOT.glob("servers/*/pyproject.toml")):
        data = tomllib.loads(pyproject.read_text(encoding="utf-8"))
        names.extend(data.get("project", {}).get("scripts", {}))
    return names


def rust_packages() -> list[str]:
    return [
        tomllib.loads(cargo.read_text(encoding="utf-8"))["package"]["name"]
        for cargo in sorted(ROOT.glob("servers/*/Cargo.toml"))
    ]


def server_command(entry: str) -> list[str]:
    exe = shutil.which(entry, path=SCRIPTS)
    if exe:
        return [exe]
    return ["uv", "run", "--no-sync", "--project", str(ROOT), entry]


def rust_command(package: str) -> list[str] | None:
    binary = RELEASE / f"{package}{'.exe' if os.name == 'nt' else ''}"
    return [str(binary)] if binary.is_file() else None


def register(entry: str, command: list[str] | None) -> bool:
    name = entry.removesuffix("-mcp")
    if command is None:
        print(f"{name}: not built; run cargo build --release -p {entry} first")
        return False
    subprocess.run([CLAUDE, "mcp", "remove", name, "-s", "user"], capture_output=True, text=True)
    done = subprocess.run(
        [CLAUDE, "mcp", "add", name, "-s", "user", "--", *command],
        capture_output=True,
        text=True,
    )
    ok = done.returncode == 0
    print(f"{name}: {'registered' if ok else 'FAILED — ' + (done.stderr or done.stdout).strip()}")
    return ok


def main() -> int:
    servers = [(entry, server_command(entry)) for entry in entry_points()]
    servers += [(package, rust_command(package)) for package in rust_packages()]
    if not servers:
        print("no servers found under servers/*")
        return 1
    results = [register(entry, command) for entry, command in sorted(servers)]
    print(f"\n{sum(results)}/{len(results)} server(s) registered at user scope.")
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
