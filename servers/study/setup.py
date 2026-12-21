"""Install the study ecosystem around the study plugin.

The plugin (study@custom-mcps) brings the study, openalex and semantic-scholar servers and holds
the optional keys and the LanguageTool location in its options (claude plugin configure). This
script installs the rest. Tiers: a default run installs the light basics; `--all` installs
everything that can be automated (system CLIs, video-audio and skills via `claude plugin
install`). Things a script cannot install (proprietary skills without a known marketplace,
web-only services) are always reported, never faked.

  uv run python servers/study/setup.py [--all]
      Global: install the light tools, the CLIs and the skill plugins (prompting unless --all).

  uv run python servers/study/setup.py --workspace <dir> [--all] [--skills-from <dir>]
      Workspace-scoped: keep config inside <dir> (TOOLKIT.md, the .env and .venv/ lines of
      .gitignore, styles/apa.csl, .claude/skills, and the video-audio entry of .mcp.json when --all
      cloned it; what those files already hold stays). Basics install the light tools
      (typst, mmdr, resvg, oxipng: official release binaries into ~/.local/bin, no browser, no Node)
      and repair pandoc when it is older than 2.11; --all adds the system CLIs, video-audio and the
      skill plugins.
"""
from __future__ import annotations

import json
import platform as platform_module
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from pathlib import Path

PLUGIN_SERVERS = Path(__file__).resolve().parent / ".mcp.json"
LAUNCHER = Path(__file__).resolve().parent / "launch.py"
PLUGIN_ROOT_VAR = "${CLAUDE_PLUGIN_ROOT}"
WARM_TIMEOUT = 300
CLAUDE = shutil.which("claude") or "claude"
GIT = shutil.which("git")
UV = shutil.which("uv")
VIDEO_AUDIO_REPO = "https://github.com/misbahsy/video-audio-mcp.git"
PLATFORM = "win" if sys.platform.startswith("win") else "mac" if sys.platform == "darwin" else "linux"
INTERACTIVE = sys.stdin.isatty()
APA_CSL_URL = "https://raw.githubusercontent.com/citation-style-language/styles/master/apa.csl"

USER_AGENT = "study-setup"
PANDOC_MIN = (2, 11)
RELEASES_API = "https://api.github.com/repos/{repo}/releases/latest"
LOCAL_BIN = Path.home() / ".local" / "bin"
ARCH = "aarch64" if platform_module.machine().lower() in ("aarch64", "arm64") else "x86_64"
TRIPLE = {"win": "pc-windows-msvc", "mac": "apple-darwin", "linux": "unknown-linux"}[PLATFORM]
OS_NAME = {"win": "win", "mac": "macos", "linux": "linux"}[PLATFORM]
ARCHIVES = (".zip", ".tar.gz", ".tar.xz")
GITIGNORE_LINES = (".env", ".venv/")

LIGHT_TOOLS = [
    {"bin": "typst", "repo": "typst/typst", "asset": "typst-{arch}-{triple}", "for": "APA papers and decks"},
    {"bin": "mmdr", "repo": "1jehuang/mermaid-rs-renderer", "asset": "mmdr-{arch}-{triple}", "for": "diagrams"},
    {"bin": "resvg", "repo": "linebender/resvg", "asset": "resvg-{os}-{arch}", "for": "SVG to PNG"},
    {"bin": "oxipng", "repo": "oxipng/oxipng", "asset": "-{arch}-{triple}", "for": "smaller PNGs"},
]

CLI_TOOLS = [
    {"bin": "pandoc", "win": "JohnMacFarlane.Pandoc", "mac": "pandoc", "linux": "pandoc"},
    {"bin": "ffmpeg", "win": "Gyan.FFmpeg", "mac": "ffmpeg", "linux": "ffmpeg"},
    {"bin": "dot", "label": "graphviz", "win": "Graphviz.Graphviz", "mac": "graphviz", "linux": "graphviz"},
]

SKILL_PLUGINS = [
    {
        "plugin": "superpowers",
        "marketplace": "claude-plugins-official",
        "provides": "brainstorming, writing-plans, systematic-debugging",
    },
]

SKILL_MANUAL = [
    {
        "name": "humanizer",
        "how": "claude plugin marketplace add <repo> ; claude plugin install humanizer@<marketplace>",
    },
    {
        "name": "docx/pptx/xlsx/pdf",
        "how": "Anthropic doc skills (proprietary): add their marketplace, then claude plugin install",
    },
]

SKILLS_README = """# Skills (project-scoped)

Skills placed here load automatically when this folder is open in Claude Code (project scope).
Plugin skills installed once at user scope are also available here, so most skills do not need
to be copied per project.

Install via Claude Code plugins:
- superpowers (brainstorming, writing-plans, systematic-debugging):
  claude plugin install superpowers@claude-plugins-official
- humanizer: add its marketplace, then claude plugin install humanizer@<marketplace>
- docx / pptx / xlsx / pdf: Anthropic document skills (proprietary), from their marketplace.

Use this folder for skills specific to this workspace (a `<name>/SKILL.md` per skill). To bundle
your own copies of existing skills into a portable workspace, run setup with
`--skills-from <your skills dir>`.
"""


def run(command: list[str], env: dict[str, str] | None = None, cwd: str | None = None) -> bool:
    done = subprocess.run(command, capture_output=True, text=True, env=env, cwd=cwd)
    if done.returncode != 0:
        tail = (done.stderr or done.stdout).strip().splitlines()[-1:] or [""]
        print(f"  ! {tail[0]}")
    return done.returncode == 0


def download(url: str, dest: Path) -> bool:
    """Some CDNs (yihui.org among them) answer 403 to urllib's default User-Agent."""
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            dest.write_bytes(response.read())
        return True
    except Exception as error:
        print(f"  ! {error}")
        return False


def fragments(pattern: str) -> list[str]:
    """Asset name parts for this system; Windows and macOS on ARM fall back to the x86_64 build."""
    archs = [ARCH] if ARCH == "x86_64" or PLATFORM == "linux" else [ARCH, "x86_64"]
    return [pattern.format(arch=arch, triple=TRIPLE, os=OS_NAME) for arch in archs]


def pick_asset(names: list[str], parts: list[str]) -> str | None:
    for part in parts:
        found = [name for name in names if part in name and name.endswith(ARCHIVES)]
        found.sort(key=lambda name: "musl" not in name)
        if found:
            return found[0]
    return None


def binary_from(archive: Path, exe: str) -> bytes | None:
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as bundle:
            member = next((info for info in bundle.infolist() if Path(info.filename).name == exe), None)
            return bundle.read(member) if member else None
    with tarfile.open(archive) as bundle:
        item = next((entry for entry in bundle.getmembers() if entry.isfile() and Path(entry.name).name == exe), None)
        handle = bundle.extractfile(item) if item else None
        return handle.read() if handle else None


def install_release(binary: str, repo: str, parts: list[str]) -> bool:
    exe = f"{binary}.exe" if PLATFORM == "win" else binary
    request = urllib.request.Request(RELEASES_API.format(repo=repo), headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            assets = {item["name"]: item["browser_download_url"] for item in json.load(response).get("assets", [])}
    except Exception as error:
        print(f"  ! {error}")
        return False
    name = pick_asset(list(assets), parts)
    if not name:
        print(f"  ! no {PLATFORM}-{ARCH} build in the latest {repo} release")
        return False
    with tempfile.TemporaryDirectory() as scratch:
        archive = Path(scratch) / name
        if not download(assets[name], archive):
            return False
        content = binary_from(archive, exe)
    if content is None:
        print(f"  ! {name} holds no {exe}")
        return False
    LOCAL_BIN.mkdir(parents=True, exist_ok=True)
    (LOCAL_BIN / exe).write_bytes(content)
    (LOCAL_BIN / exe).chmod(0o755)
    return True


def install_light_tools(auto: bool) -> None:
    print(f"\n== light tools (release binaries -> {LOCAL_BIN}) ==")
    for tool in LIGHT_TOOLS:
        label = f"{tool['bin']} ({tool['for']})"
        if shutil.which(tool["bin"]):
            print(f"  {label}: already installed")
            continue
        if not (auto or confirm(f"install {label}?")):
            print(f"  {label}: skipped (see TOOLKIT.md)")
            continue
        ok = install_release(tool["bin"], tool["repo"], fragments(tool["asset"]))
        print(f"  {label}: {'installed' if ok else 'install manually (see TOOLKIT.md)'}")
    if not shutil.which("typst") and (LOCAL_BIN / ("typst.exe" if PLATFORM == "win" else "typst")).exists():
        print(f"  add {LOCAL_BIN} to PATH so the tools are found")


def _ask(prompt: str) -> str | None:
    try:
        return input(prompt).strip()
    except EOFError:
        return None


def confirm(prompt: str) -> bool:
    if not INTERACTIVE:
        return False
    answer = _ask(f"{prompt} [Y/n] ")
    return answer is not None and answer.lower() in ("", "y", "yes")


def install_cli(auto: bool) -> None:
    print("\n== system CLIs ==")
    for tool in CLI_TOOLS:
        label = tool.get("label", tool["bin"])
        if shutil.which(tool["bin"]):
            print(f"  {label}: already installed")
            continue
        do = auto or confirm(f"install {label}?")
        if not do:
            print(f"  {label}: skipped (see TOOLKIT.md)")
            continue
        if PLATFORM == "win" and shutil.which("winget"):
            ok = run([
                "winget", "install", "--id", tool["win"], "-e", "--source", "winget",
                "--accept-package-agreements", "--accept-source-agreements",
            ])
        elif PLATFORM == "mac" and shutil.which("brew"):
            ok = run(["brew", "install", tool["mac"]])
        elif PLATFORM == "linux" and shutil.which("apt"):
            ok = run(["sudo", "apt", "install", "-y", tool["linux"]])
        else:
            ok = False
        print(f"  {label}: {'installed' if ok else 'install manually (see TOOLKIT.md)'}")
    print("  d2: manual (no verified per-OS installer); see https://d2lang.com")


def pandoc_version() -> tuple[int, ...] | None:
    binary = shutil.which("pandoc")
    if not binary:
        return None
    done = subprocess.run([binary, "--version"], capture_output=True, text=True)
    if done.returncode != 0 or not done.stdout.strip():
        return None
    parts = done.stdout.splitlines()[0].split()[-1].split(".")
    numbers = tuple(int(part) for part in parts if part.isdigit())
    return numbers or None


def install_pandoc_local() -> bool:
    """Distro pandoc is often older than 2.11, where `--citeproc` replaced the separate
    pandoc-citeproc filter; fetch the official static build into ~/.local/bin, no root needed."""
    if PLATFORM != "linux":
        return False
    return install_release("pandoc", "jgm/pandoc", [f"linux-{'arm64' if ARCH == 'aarch64' else 'amd64'}.tar.gz"])


def ensure_pandoc(auto: bool) -> None:
    print("\n== pandoc (automatic APA bibliography) ==")
    version = pandoc_version()
    minimum = ".".join(str(part) for part in PANDOC_MIN)
    if version and version >= PANDOC_MIN:
        print(f"  pandoc {'.'.join(str(part) for part in version)}: --citeproc available")
        return
    state = "not installed" if version is None else f"{'.'.join(str(part) for part in version)} is too old"
    print(f"  {state}; --citeproc needs pandoc {minimum}+")
    if not (auto or confirm(f"install the official pandoc build into {LOCAL_BIN}?")):
        print("  skipped (see TOOLKIT.md)")
        return
    if install_pandoc_local():
        print(f"  installed -> {LOCAL_BIN / 'pandoc'}  (ensure {LOCAL_BIN} is on PATH)")
    else:
        print("  install manually: https://github.com/jgm/pandoc/releases")


def install_skills(auto: bool) -> None:
    print("\n== skills (Claude Code plugins) ==")
    if not auto:
        print("  skipped (run with --all). To add them yourself:")
        for plugin in SKILL_PLUGINS:
            print(f"    claude plugin install {plugin['plugin']}@{plugin['marketplace']}  ({plugin['provides']})")
        for manual in SKILL_MANUAL:
            print(f"    {manual['name']}: {manual['how']}")
        return
    for plugin in SKILL_PLUGINS:
        ok = run([CLAUDE, "plugin", "install", f"{plugin['plugin']}@{plugin['marketplace']}"])
        print(f"  {plugin['plugin']}: {'installed' if ok else 'FAILED'} ({plugin['provides']})")
    for manual in SKILL_MANUAL:
        print(f"  {manual['name']}: manual -> {manual['how']}")


def warm_bundled_servers() -> None:
    """Start each bundled third-party server once with no input, so npx and uvx download it now and
    the first Claude Code session connects within its 30 s limit."""
    print("\n== bundled servers (first download) ==")
    servers = json.loads(PLUGIN_SERVERS.read_text(encoding="utf-8"))["mcpServers"]
    for name, spec in servers.items():
        if any(PLUGIN_ROOT_VAR in arg for arg in spec["args"]):
            continue
        command = [shutil.which(spec["command"]) or spec["command"], *spec["args"]]
        try:
            subprocess.run(command, capture_output=True, stdin=subprocess.DEVNULL, timeout=WARM_TIMEOUT)
            print(f"  {name}: cached")
        except (OSError, subprocess.TimeoutExpired) as error:
            print(f"  {name}: not cached ({error.__class__.__name__}); it downloads on first use")


def write_toolkit(workspace: Path) -> None:
    done = subprocess.run(
        [sys.executable, str(LAUNCHER), "toolkit"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", stdin=subprocess.DEVNULL,
    )
    if done.returncode != 0:
        detail = (done.stderr or done.stdout).strip().splitlines()
        print(f"  TOOLKIT.md not written: {detail[-1] if detail else 'the study binary did not start'}")
        return
    (workspace / "TOOLKIT.md").write_text(done.stdout.strip() + "\n", encoding="utf-8", newline="\n")


def write_mcp_json(workspace: Path) -> None:
    video = workspace / "external" / "video-audio-mcp"
    if not (video / "server.py").exists():
        return
    path = workspace / ".mcp.json"
    try:
        data = json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}
    except json.JSONDecodeError:
        print(f"  {path.name} is not valid JSON; video-audio not added")
        return
    data.setdefault("mcpServers", {})["video-audio"] = {
        "command": "uv", "args": ["run", "--directory", str(video), "server.py"],
    }
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"added video-audio to {path}")


def update_gitignore(workspace: Path) -> None:
    path = workspace / ".gitignore"
    current = path.read_text(encoding="utf-8").splitlines() if path.exists() else []
    missing = [line for line in GITIGNORE_LINES if line not in current]
    if missing:
        path.write_text("\n".join(current + missing) + "\n", encoding="utf-8", newline="\n")


def install_video_audio(workspace: Path) -> None:
    print("\n== video-audio MCP (misbahsy/video-audio-mcp) ==")
    dest = workspace / "external" / "video-audio-mcp"
    if (dest / ".venv").exists():
        print("  already installed")
        return
    if not (dest / "server.py").exists():
        if not GIT:
            print("  git not found; skipping")
            return
        dest.parent.mkdir(parents=True, exist_ok=True)
        if not run([GIT, "clone", "--depth", "1", VIDEO_AUDIO_REPO, str(dest)]):
            print("  clone failed")
            return
    (dest / ".python-version").write_text("3.13\n", encoding="utf-8", newline="\n")
    if UV and run([UV, "sync"], cwd=str(dest)):
        print(f"  installed at {dest}")
    else:
        print(f"  cloned at {dest} (uv sync failed; run it there to finish)")


def write_skills_dir(workspace: Path, skills_from: str) -> None:
    print("\n== skills folder (.claude/skills) ==")
    skills_dir = workspace / ".claude" / "skills"
    skills_dir.mkdir(parents=True, exist_ok=True)
    (skills_dir / "README.md").write_text(SKILLS_README, encoding="utf-8", newline="\n")
    print(f"  {skills_dir}")
    if not skills_from:
        return
    source = Path(skills_from).expanduser()
    if not source.is_dir():
        print(f"  skills-from not found: {source}")
        return
    for entry in sorted(source.iterdir()):
        if entry.is_dir() and (entry / "SKILL.md").exists():
            dest = skills_dir / entry.name
            if dest.exists():
                print(f"  {entry.name}: already present")
            else:
                shutil.copytree(entry, dest)
                print(f"  {entry.name}: copied")


def workspace_setup(workspace: Path, all_: bool, skills_from: str) -> None:
    workspace.mkdir(parents=True, exist_ok=True)
    print(f"Workspace setup -> {workspace}  (mode: {'all' if all_ else 'basics'})")
    if all_:
        install_video_audio(workspace)
    write_mcp_json(workspace)
    warm_bundled_servers()
    write_toolkit(workspace)
    update_gitignore(workspace)

    styles = workspace / "styles"
    styles.mkdir(parents=True, exist_ok=True)
    print("\n== apa.csl ==")
    if (styles / "apa.csl").exists():
        print("  styles/apa.csl: already present")
    else:
        print(f"  styles/apa.csl: {'downloaded' if download(APA_CSL_URL, styles / 'apa.csl') else 'download failed'}")

    write_skills_dir(workspace, skills_from)

    install_light_tools(auto=True)
    ensure_pandoc(auto=all_)

    if all_:
        install_cli(auto=True)
        install_skills(auto=True)
    else:
        install_skills(auto=False)
        print("\nbasics done. Run with --all to also clone video-audio, install the system CLIs and skills.")
    print("\nOpen this folder in Claude Code. The study plugin (study@custom-mcps) brings the study,"
          " openalex and semantic-scholar servers; keys and the LanguageTool location are its options:"
          " claude plugin configure study@custom-mcps. .mcp.json here only lists video-audio when cloned.")


def global_setup(all_: bool) -> None:
    print(f"Global ecosystem setup  (mode: {'all' if all_ else 'basics'})")
    print(f"platform={PLATFORM} interactive={INTERACTIVE}")
    warm_bundled_servers()
    install_light_tools(auto=all_)
    install_cli(auto=all_)
    ensure_pandoc(auto=all_)
    install_skills(auto=all_)
    if not all_:
        print("\nbasics done. Run with --all to install the light tools, CLIs and skills without prompts.")


def _flag_value(args: list[str], name: str) -> str:
    if name in args:
        index = args.index(name)
        if index + 1 < len(args):
            return args[index + 1]
    return ""


def main() -> int:
    args = sys.argv[1:]
    all_ = "--all" in args
    if "--workspace" in args:
        target = _flag_value(args, "--workspace")
        if not target:
            print("usage: setup.py --workspace <dir> [--all] [--skills-from <dir>]")
            return 1
        workspace_setup(Path(target).expanduser(), all_, _flag_value(args, "--skills-from"))
    else:
        global_setup(all_)
    return 0


if __name__ == "__main__":
    sys.exit(main())
