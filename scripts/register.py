"""Register every server in this workspace with Claude Code at user scope."""
from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLAUDE = shutil.which("claude") or "claude"
RELEASE = ROOT / "target" / "release"
PLUGIN_ROOT = "PLUGIN_ROOT"


def rust_packages() -> list[tuple[str, Path]]:
    return [
        (tomllib.loads(cargo.read_text(encoding="utf-8"))["package"]["name"], cargo.parent)
        for cargo in sorted(ROOT.glob("servers/*/Cargo.toml"))
    ]


def rust_env(folder: Path) -> dict[str, str]:
    return {PLUGIN_ROOT: str(folder)} if (folder / "pyproject.toml").is_file() else {}


def rust_command(package: str) -> list[str] | None:
    binary = RELEASE / f"{package}{'.exe' if os.name == 'nt' else ''}"
    return [str(binary)] if binary.is_file() else None


def register(entry: str, command: list[str] | None, env: dict[str, str]) -> bool:
    name = entry.removesuffix("-mcp")
    if command is None:
        print(f"{name}: not built; run cargo build --release -p {entry} first")
        return False
    flags = [arg for key, value in env.items() for arg in ("-e", f"{key}={value}")]
    subprocess.run([CLAUDE, "mcp", "remove", name, "-s", "user"], capture_output=True, text=True)
    done = subprocess.run(
        [CLAUDE, "mcp", "add", name, "-s", "user", *flags, "--", *command],
        capture_output=True,
        text=True,
    )
    ok = done.returncode == 0
    print(f"{name}: {'registered' if ok else 'FAILED — ' + (done.stderr or done.stdout).strip()}")
    return ok


def main() -> int:
    servers = [(package, rust_command(package), rust_env(folder)) for package, folder in rust_packages()]
    if not servers:
        print("no servers found under servers/*")
        return 1
    results = [register(*server) for server in servers]
    print(f"\n{sum(results)}/{len(results)} server(s) registered at user scope.")
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
