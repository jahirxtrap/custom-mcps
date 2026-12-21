from __future__ import annotations

import json
import tarfile
import zipfile
from importlib import util
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SETUP_SPEC = util.spec_from_file_location("study_setup", ROOT / "servers" / "study" / "setup.py")
SETUP = util.module_from_spec(SETUP_SPEC)
SETUP_SPEC.loader.exec_module(SETUP)


def test_workspace_registers_no_server_of_its_own(tmp_path):
    SETUP.write_mcp_json(tmp_path)
    assert not (tmp_path / ".mcp.json").exists()


def test_workspace_mcp_json_lists_only_the_cloned_video_audio(tmp_path):
    server = tmp_path / "external" / "video-audio-mcp" / "server.py"
    server.parent.mkdir(parents=True)
    server.write_text("", encoding="utf-8")
    SETUP.write_mcp_json(tmp_path)
    servers = json.loads((tmp_path / ".mcp.json").read_text(encoding="utf-8"))["mcpServers"]
    assert list(servers) == ["video-audio"]
    assert servers["video-audio"]["args"][-1] == "server.py"


def test_warming_starts_each_bundled_server_once_and_skips_the_plugin_own(monkeypatch):
    started = []

    def fake_run(command, **kwargs):
        started.append(command)
        assert kwargs["stdin"] is SETUP.subprocess.DEVNULL

    monkeypatch.setattr(SETUP.subprocess, "run", fake_run)
    monkeypatch.setattr(SETUP.shutil, "which", lambda name: f"/usr/bin/{name}")
    SETUP.warm_bundled_servers()
    assert [command[0] for command in started] == ["/usr/bin/npx", "/usr/bin/uvx"]
    assert not any(SETUP.PLUGIN_ROOT_VAR in arg for command in started for arg in command)


TYPST = [
    "typst-aarch64-apple-darwin.tar.xz", "typst-aarch64-pc-windows-msvc.zip", "typst-aarch64-unknown-linux-musl.tar.xz",
    "typst-documentation.pdf", "typst-x86_64-apple-darwin.tar.xz", "typst-x86_64-pc-windows-msvc.zip",
    "typst-x86_64-unknown-linux-musl.tar.xz",
]
OXIPNG = [
    "oxipng-10.2.1-aarch64-apple-darwin.tar.gz", "oxipng-10.2.1-aarch64-unknown-linux-gnu.tar.gz",
    "oxipng-10.2.1-aarch64-unknown-linux-musl.tar.gz", "oxipng-10.2.1-x86_64-pc-windows-msvc.zip",
    "oxipng-10.2.1-x86_64-unknown-linux-gnu.tar.gz", "oxipng-10.2.1-x86_64-unknown-linux-musl.tar.gz",
    "oxipng_10.2.1-1_amd64.deb",
]
RESVG = ["resvg-explorer-extension.exe", "resvg-win-x86_64.zip", "usvg-win-x86_64.zip", "resvg-linux-aarch64.tar.gz"]


def _system(monkeypatch, platform, arch):
    triple = {"win": "pc-windows-msvc", "mac": "apple-darwin", "linux": "unknown-linux"}[platform]
    os_name = {"win": "win", "mac": "macos", "linux": "linux"}[platform]
    for name, value in (("PLATFORM", platform), ("ARCH", arch), ("TRIPLE", triple), ("OS_NAME", os_name)):
        monkeypatch.setattr(SETUP, name, value)


def test_release_asset_matches_the_system(monkeypatch):
    cases = [
        ("win", "x86_64", "typst-{arch}-{triple}", TYPST, "typst-x86_64-pc-windows-msvc.zip"),
        ("mac", "aarch64", "typst-{arch}-{triple}", TYPST, "typst-aarch64-apple-darwin.tar.xz"),
        ("linux", "aarch64", "-{arch}-{triple}", OXIPNG, "oxipng-10.2.1-aarch64-unknown-linux-musl.tar.gz"),
        ("win", "aarch64", "-{arch}-{triple}", OXIPNG, "oxipng-10.2.1-x86_64-pc-windows-msvc.zip"),
        ("win", "x86_64", "resvg-{os}-{arch}", RESVG, "resvg-win-x86_64.zip"),
        ("linux", "x86_64", "resvg-{os}-{arch}", RESVG, None),
    ]
    for platform, arch, pattern, names, expected in cases:
        _system(monkeypatch, platform, arch)
        assert SETUP.pick_asset(names, SETUP.fragments(pattern)) == expected, (platform, arch, pattern)


def test_binary_comes_out_of_zip_and_tar_archives(tmp_path):
    with zipfile.ZipFile(tmp_path / "tool.zip", "w") as bundle:
        bundle.writestr("tool-1.0/README.md", "readme")
        bundle.writestr("tool-1.0/tool.exe", "windows binary")
    source = tmp_path / "tool"
    source.write_text("unix binary", encoding="utf-8")
    with tarfile.open(tmp_path / "tool.tar.xz", "w:xz") as bundle:
        bundle.add(source, arcname="tool-1.0/bin/tool")
    assert SETUP.binary_from(tmp_path / "tool.zip", "tool.exe") == b"windows binary"
    assert SETUP.binary_from(tmp_path / "tool.tar.xz", "tool") == b"unix binary"
    assert SETUP.binary_from(tmp_path / "tool.zip", "other") is None


def test_toolkit_comes_from_the_study_binary(tmp_path, monkeypatch):
    commands = []

    def fake_run(command, **kwargs):
        commands.append(command)
        return SETUP.subprocess.CompletedProcess(command, 0, "# Study toolkit (ecosystem)\n", "")

    monkeypatch.setattr(SETUP.subprocess, "run", fake_run)
    SETUP.write_toolkit(tmp_path)
    assert commands[0][1:] == [str(SETUP.LAUNCHER), "toolkit"]
    assert (tmp_path / "TOOLKIT.md").read_text(encoding="utf-8") == "# Study toolkit (ecosystem)\n"

    failed = SETUP.subprocess.CompletedProcess([], 1, "", "could not fetch the release\n")
    monkeypatch.setattr(SETUP.subprocess, "run", lambda command, **kwargs: failed)
    (tmp_path / "TOOLKIT.md").unlink()
    SETUP.write_toolkit(tmp_path)
    assert not (tmp_path / "TOOLKIT.md").exists()


def test_workspace_files_keep_what_they_already_hold(tmp_path):
    (tmp_path / ".gitignore").write_text("notes/\n.env\n", encoding="utf-8")
    SETUP.update_gitignore(tmp_path)
    assert (tmp_path / ".gitignore").read_text(encoding="utf-8") == "notes/\n.env\n.venv/\n"
    SETUP.update_gitignore(tmp_path)
    assert "*.png" not in (tmp_path / ".gitignore").read_text(encoding="utf-8")

    server = tmp_path / "external" / "video-audio-mcp" / "server.py"
    server.parent.mkdir(parents=True)
    server.write_text("", encoding="utf-8")
    (tmp_path / ".mcp.json").write_text(json.dumps({"mcpServers": {"mine": {"command": "x"}}}), encoding="utf-8")
    SETUP.write_mcp_json(tmp_path)
    servers = json.loads((tmp_path / ".mcp.json").read_text(encoding="utf-8"))["mcpServers"]
    assert list(servers) == ["mine", "video-audio"]
