from __future__ import annotations

import json
import re
import tomllib
from importlib import util
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
PIN_SPEC = util.spec_from_file_location("pin", ROOT / "scripts" / "pin.py")
PIN = util.module_from_spec(PIN_SPEC)
PIN_SPEC.loader.exec_module(PIN)
AUTHOR = "jahirtrap"
REPOSITORY = "https://github.com/jahirxtrap/custom-mcps"
PYTHON_SERVERS = sorted(path.parent.name for path in (ROOT / "servers").glob("*/pyproject.toml"))
RUST_SERVERS = sorted(path.parent.name for path in (ROOT / "servers").glob("*/Cargo.toml"))
SERVERS = sorted(PYTHON_SERVERS + RUST_SERVERS)
WORKSPACE = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
CARGO_WORKSPACE = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
MARKETPLACE = json.loads((ROOT / ".claude-plugin" / "marketplace.json").read_text(encoding="utf-8"))


def _project(name: str) -> dict:
    return tomllib.loads((ROOT / "servers" / name / "pyproject.toml").read_text(encoding="utf-8"))["project"]


def _package(name: str) -> dict:
    return tomllib.loads((ROOT / "servers" / name / "Cargo.toml").read_text(encoding="utf-8"))["package"]


def _version(name: str) -> str:
    return _package(name)["version"] if name in RUST_SERVERS else _project(name)["version"]


def _read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def _entry(name: str) -> dict:
    return next(plugin for plugin in MARKETPLACE["plugins"] if plugin["name"] == name)


def test_marketplace_lists_every_server_once():
    assert sorted(plugin["name"] for plugin in MARKETPLACE["plugins"]) == SERVERS
    assert MARKETPLACE["name"] == "custom-mcps"
    assert MARKETPLACE["owner"]["name"] == AUTHOR


@pytest.mark.parametrize("name", SERVERS)
def test_plugin_manifest_matches_its_server(name):
    manifest = _read_json(ROOT / "servers" / name / ".claude-plugin" / "plugin.json")
    entry = _entry(name)

    assert manifest["name"] == name
    assert manifest["version"] == entry["version"] == _version(name)
    assert manifest["description"] == entry["description"]
    assert manifest["keywords"] == entry["tags"]
    assert manifest["author"]["name"] == AUTHOR
    assert manifest["repository"] == REPOSITORY
    assert manifest["homepage"] == f"{REPOSITORY}/tree/master/servers/{name}"
    assert manifest["icon"] == "./assets/icon.svg"
    assert (ROOT / "servers" / name / "assets" / "icon.svg").is_file()
    assert entry["source"] == f"./servers/{name}"


@pytest.mark.parametrize("name", PYTHON_SERVERS)
def test_plugin_launches_its_installed_copy(name):
    launched = _read_json(ROOT / "servers" / name / ".mcp.json")["mcpServers"]
    project = _project(name)
    module = next(iter(project["scripts"].values())).split(".")[0]
    installed = "${CLAUDE_PLUGIN_ROOT}"
    run = ["run", "--no-project", "--python", project["requires-python"]]
    pinned = ["--with-requirements", f"{installed}/{PIN.CONSTRAINTS}"]

    own = launched[name]
    assert (own["command"], own["args"]) == ("uv", [*run, *pinned, "python", "-m", module])
    assert own["env"]["PYTHONPATH"] == f"{installed}/src"


@pytest.mark.parametrize("name", SERVERS)
def test_bundled_servers_are_pinned_and_every_option_is_declared_and_used(name):
    launched = _read_json(ROOT / "servers" / name / ".mcp.json")["mcpServers"]
    manifest = _read_json(ROOT / "servers" / name / ".claude-plugin" / "plugin.json")
    declared = set(manifest.get("userConfig", {}))
    used = set(re.findall(r"\$\{user_config\.(\w+)\}", json.dumps(launched)))

    for other, spec in launched.items():
        if other != name:
            assert any(re.search(r"(?:@|==)\d+\.\d+\.\d+$", arg) for arg in spec["args"]), f"{other} is not pinned"
    assert used == declared


@pytest.mark.parametrize("name", PYTHON_SERVERS)
def test_plugin_needs_nothing_outside_its_folder(name):
    server = ROOT / "servers" / name
    tool = tomllib.loads((server / "pyproject.toml").read_text(encoding="utf-8"))["tool"]

    assert "sources" not in tool.get("uv", {})
    assert all((server / package).is_dir() for package in tool["hatch"]["build"]["targets"]["wheel"]["packages"])


@pytest.mark.parametrize("name", PYTHON_SERVERS)
def test_plugin_pins_what_the_lock_pins(name):
    server = ROOT / "servers" / name

    assert (server / PIN.CONSTRAINTS).read_text(encoding="utf-8") == PIN.pinned(server)


@pytest.mark.parametrize("name", RUST_SERVERS)
def test_rust_plugin_launches_its_release_binary_through_uv(name):
    server = ROOT / "servers" / name
    own = _read_json(server / ".mcp.json")["mcpServers"][name]
    assert own["command"] == "uv"
    assert own["args"] == ["run", "--no-project", "--python", ">=3.11", "python", "${CLAUDE_PLUGIN_ROOT}/launch.py"]
    assert (server / "launch.py").is_file() and "env" not in own
    assert _package(name)["name"] == f"{name}-mcp"


@pytest.mark.parametrize("name", RUST_SERVERS)
def test_rust_server_lives_in_the_cargo_workspace_and_out_of_the_uv_one(name):
    assert f"servers/{name}" in CARGO_WORKSPACE["workspace"]["members"]
    assert f"servers/{name}" in WORKSPACE["tool"]["uv"]["workspace"]["exclude"]
    assert f"{name}-mcp" not in WORKSPACE["project"]["dependencies"]

