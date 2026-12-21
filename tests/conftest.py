from __future__ import annotations

import asyncio
import functools
import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest
from fastmcp import Client
from fastmcp.client.transports import StdioTransport

ROOT = Path(__file__).resolve().parents[1]
RUST_SERVERS = sorted(path.parent.name for path in (ROOT / "servers").glob("*/Cargo.toml"))
INITIALIZE = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
    "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"},
}}


class RustServer:
    def __init__(self, binary: Path, env: dict[str, str] | None = None):
        self.binary = binary
        self.env = env

    def with_env(self, **values: str) -> RustServer:
        return RustServer(self.binary, {**(self.env or os.environ), **values})

    def _session(self, work):
        async def run():
            async with Client(StdioTransport(command=str(self.binary), args=[], env=self.env)) as client:
                return await work(client)

        return asyncio.run(run())

    def tools(self) -> list[str]:
        async def work(client):
            return sorted(tool.name for tool in await client.list_tools())

        return self._session(work)

    def result(self, tool: str, **args):
        async def work(client):
            return await client.call_tool(tool, args, raise_on_error=False)

        return self._session(work)

    def call(self, tool: str, **args):
        result = self.result(tool, **args)
        text = result.content[0].text
        if result.is_error:
            return text
        try:
            return json.loads(text)
        except json.JSONDecodeError:
            return text

    def info(self) -> dict:
        answer = subprocess.run([str(self.binary)], input=json.dumps(INITIALIZE) + "\n", capture_output=True, text=True)
        return json.loads(answer.stdout.splitlines()[0])["result"]


@functools.cache
def built() -> bool:
    cargo = shutil.which("cargo")
    if cargo is None:
        return False
    subprocess.run(
        [cargo, "build", "--release", "--locked", "--workspace"],
        cwd=ROOT, check=True, capture_output=True, stdin=subprocess.DEVNULL,
    )
    return True


def binary(name: str) -> Path:
    if not built():
        pytest.skip("cargo is not available")
    return ROOT / "target" / "release" / f"{name}-mcp{'.exe' if os.name == 'nt' else ''}"


def server(name: str) -> RustServer:
    folder = ROOT / "servers" / name
    if not (folder / "pyproject.toml").is_file():
        return RustServer(binary(name))
    env = {key: value for key, value in os.environ.items() if key != "VIRTUAL_ENV"}
    return RustServer(binary(name), {**env, "PLUGIN_ROOT": str(folder)})


@pytest.fixture(scope="session")
def rust_binary():
    return binary


@pytest.fixture(scope="session")
def rust_server():
    return server
