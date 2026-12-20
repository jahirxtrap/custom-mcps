from __future__ import annotations

import asyncio
import functools
import hashlib
import json
import os
import shutil
import threading
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from importlib import util
from pathlib import Path

import pytest
from fastmcp import Client
from fastmcp.client.transports import StdioTransport

ROOT = Path(__file__).resolve().parents[1]
RUST_SERVERS = sorted(path.parent for path in (ROOT / "servers").glob("*/Cargo.toml"))
SPEC = util.spec_from_file_location("launch", ROOT / "servers" / "i18n" / "launch.py")
LAUNCH = util.module_from_spec(SPEC)
SPEC.loader.exec_module(LAUNCH)


def test_every_rust_server_ships_the_same_launcher():
    launchers = {(server / "launch.py").read_bytes() for server in RUST_SERVERS}
    assert len(launchers) == 1


def test_target_covers_every_release_build():
    cases = [
        ("win32", "AMD64", "x86_64-pc-windows-msvc"), ("win32", "ARM64", "aarch64-pc-windows-msvc"),
        ("darwin", "x86_64", "x86_64-apple-darwin"), ("darwin", "arm64", "aarch64-apple-darwin"),
        ("linux", "x86_64", "x86_64-unknown-linux-musl"), ("linux", "aarch64", "aarch64-unknown-linux-musl"),
    ]
    for system, machine, expected in cases:
        assert LAUNCH.target(system, machine) == expected
    with pytest.raises(SystemExit):
        LAUNCH.target("sunos5", "sparc")
    assert LAUNCH.asset("i18n", "1.2.3", "aarch64-pc-windows-msvc") == "i18n-1.2.3-aarch64-pc-windows-msvc.exe"
    assert LAUNCH.asset("i18n", "1.2.3", "aarch64-apple-darwin") == "i18n-1.2.3-aarch64-apple-darwin"


@pytest.fixture
def release(tmp_path):
    folder = tmp_path / "release"
    folder.mkdir()
    handler = functools.partial(SimpleHTTPRequestHandler, directory=str(folder))
    server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    yield folder, f"http://127.0.0.1:{server.server_address[1]}"
    server.shutdown()


def test_install_checks_the_digest_before_keeping_the_binary(release, tmp_path):
    folder, base = release
    (folder / "tool-1.0.0-x").write_bytes(b"binary")
    digest = hashlib.sha256(b"binary").hexdigest()
    (folder / "SHA256SUMS").write_text(f"{digest}  tool-1.0.0-x\n{'0' * 64}  other\n", encoding="utf-8")
    destination = tmp_path / "plugin" / "bin" / "tool-1.0.0-x"
    LAUNCH.install(base, "tool-1.0.0-x", destination)
    assert destination.read_bytes() == b"binary"
    assert os.name == "nt" or os.access(destination, os.X_OK)

    (folder / "SHA256SUMS").write_text(f"{'0' * 64}  tool-1.0.0-x\n", encoding="utf-8")
    tampered = tmp_path / "other" / "bin" / "tool-1.0.0-x"
    with pytest.raises(SystemExit):
        LAUNCH.install(base, "tool-1.0.0-x", tampered)
    assert not tampered.exists()


def test_the_plugin_command_starts_the_cached_binary(rust_binary, tmp_path):
    source = ROOT / "servers" / "i18n"
    plugin = tmp_path / "i18n"
    shutil.copytree(source / ".claude-plugin", plugin / ".claude-plugin")
    shutil.copy2(source / "launch.py", plugin / "launch.py")
    version = json.loads((plugin / ".claude-plugin" / "plugin.json").read_text(encoding="utf-8"))["version"]
    cached = plugin / "bin" / LAUNCH.asset("i18n", version, LAUNCH.target())
    cached.parent.mkdir()
    shutil.copy2(rust_binary("i18n"), cached)
    spec = json.loads((source / ".mcp.json").read_text(encoding="utf-8"))["mcpServers"]["i18n"]
    args = [arg.replace("${CLAUDE_PLUGIN_ROOT}", str(plugin)) for arg in spec["args"]]
    env = {key: value for key, value in os.environ.items() if key != "VIRTUAL_ENV"}

    async def run():
        async with Client(StdioTransport(command=spec["command"], args=args, env=env)) as client:
            return sorted(tool.name for tool in await client.list_tools())

    assert asyncio.run(run()) == ["check_format", "completeness", "find_unused", "i18n_guide", "locale_diff"]
