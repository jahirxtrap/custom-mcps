from __future__ import annotations

import asyncio
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest
from fastmcp import Client
from fastmcp.client.transports import StdioTransport

PLUGIN = Path(__file__).resolve().parents[1] / "servers" / "devkit"
LAUNCH = ["run", "--no-project", "--python", ">=3.11", "python", "${CLAUDE_PLUGIN_ROOT}/launch.py"]


@pytest.fixture(scope="module")
def devkit(rust_server):
    return rust_server("devkit")


def _hooks():
    return json.loads((PLUGIN / "hooks" / "hooks.json").read_text(encoding="utf-8"))["hooks"]


def _hook(rust_binary, name, event=None):
    return subprocess.run(
        [str(rust_binary("devkit")), "hook", name],
        input=json.dumps(event) if event is not None else "", capture_output=True, text=True, encoding="utf-8",
    )


def test_devkit_registers_tools(devkit):
    assert devkit.tools() == [
        "commit_style", "conventions", "find_comments", "find_duplication", "find_format", "find_hardcoded",
        "find_inconsistent", "find_limits", "review",
    ]


def test_find_hardcoded_skips_members_links_selectors_and_token_definitions(devkit, tmp_path):
    (tmp_path / "store.ts").write_text(
        "class S {\n  #add = 1;\n  run() { return this.#add; }\n}\nconst link = 'https://example.org/page#bad';\n"
        'const accent = "#e9b44c";\nconst id = 0x1a45dfa3;\nconst tint = 0x80ff0000;\n',
        encoding="utf-8",
    )
    (tmp_path / "View.svelte").write_text(
        '<script>\n  const ok = true;\n</script>\n<a href="#bad">x</a>\n<svg><path fill="url(#abc)" /></svg>\n'
        "<style>\n  #add {\n    --accent: #fff;\n    color: #123456;\n  }\n</style>\n",
        encoding="utf-8",
    )
    (tmp_path / "lib.rs").write_text(
        '#[derive(Debug)]\nstruct A;\nconst R: &str = r#"x"#;\n#[cfg(test)]\nconst C: &str = "#ff0000";\n',
        encoding="utf-8",
    )
    (tmp_path / "tests").mkdir()
    (tmp_path / "tests" / "colors.ts").write_text('export const fixture = "#123456";\n', encoding="utf-8")
    report = devkit.call("find_hardcoded", path=str(tmp_path))
    assert report["scanned_files"] == 3
    assert sorted((hit["file"], hit["line"]) for hit in report["hits"]) == [
        ("View.svelte", 9), ("store.ts", 6), ("store.ts", 8),
    ]


def test_find_duplication_joins_consecutive_windows(devkit, tmp_path):
    body = "".join(f"value_{index} = compute({index})\n" for index in range(8))
    for name in ("a.py", "b.py"):
        (tmp_path / name).write_text(body, encoding="utf-8")
    report = devkit.call("find_duplication", path=str(tmp_path))
    assert report["duplicate_blocks"] == 1 and report["blocks"][0]["lines"] == 8


def _repo(folder: Path):
    def git(*args: str) -> None:
        identity = ["-c", "user.name=test", "-c", "user.email=test@example.org"]
        subprocess.run(["git", *identity, "-C", str(folder), *args], check=True, capture_output=True)

    git("init", "-q")
    return git


def test_review_reports_only_what_the_change_introduced(devkit, tmp_path):
    git = _repo(tmp_path)
    (tmp_path / "app.ts").write_text("// old note\nexport const a = 1;\n", encoding="utf-8")
    git("add", ".")
    git("commit", "-q", "-m", "init")
    (tmp_path / "app.ts").write_text(
        '// old note\nexport const a = 1;\n// new note\nexport const color = "#123456";\n', encoding="utf-8"
    )
    (tmp_path / "fresh.ts").write_text("// fresh note\nexport const b = 2;\n", encoding="utf-8")
    report = devkit.call("review", path=str(tmp_path))
    assert (report["against"], report["changed_files"], report["reviewed_files"]) == ("HEAD", 2, 2)
    assert [(hit["file"], hit["line"]) for hit in report["introduced"]["comments"]] == [("app.ts", 3), ("fresh.ts", 1)]
    assert [(hit["file"], hit["line"]) for hit in report["introduced"]["hardcoded"]] == [("app.ts", 4)]
    assert report["already_there"]["comments"] == 1 and report["introduced_count"] == 3
    assert "bad revision" in devkit.result("review", path=str(tmp_path), base="nowhere").content[0].text
    smuggled = devkit.result("review", path=str(tmp_path), base=f"--output={tmp_path / 'written.txt'}")
    assert smuggled.is_error and not (tmp_path / "written.txt").exists()
    assert devkit.call("review", path=str(tmp_path), base="HEAD")["introduced_count"] == 3


def test_review_runs_the_linters_the_project_configures(devkit, tmp_path):
    if shutil.which("ruff") is None:
        pytest.skip("ruff is not on PATH")
    git = _repo(tmp_path)
    (tmp_path / "pyproject.toml").write_text('[tool.ruff.lint]\nselect = ["F"]\n', encoding="utf-8")
    (tmp_path / "app.py").write_text("import os\n\nvalue = 1\n", encoding="utf-8")
    git("add", ".")
    git("commit", "-q", "-m", "init")
    (tmp_path / "app.py").write_text("import os\nimport sys\n\nvalue = 1\n", encoding="utf-8")
    [ruff] = devkit.call("review", path=str(tmp_path), linters=True)["linters"]
    assert (ruff["linter"], ruff["folder"], ruff["files"]) == ("ruff", ".", 1)
    assert [(hit["file"], hit["line"], hit["code"]) for hit in ruff["introduced"]] == [("app.py", 2, "F401")]
    assert (ruff["introduced_count"], ruff["already_there"], ruff["elsewhere"]) == (1, 1, 0)
    assert devkit.call("review", path=str(tmp_path))["linters"] == []


def test_review_runs_linters_on_half_the_cores_at_most(devkit, tmp_path):
    if shutil.which("node") is None:
        pytest.skip("node is not on PATH")
    git = _repo(tmp_path)
    log = tmp_path / "log"
    log.mkdir()
    script = (
        "const fs = require('fs');\nconst start = Date.now();\n"
        f"setTimeout(() => {{ fs.writeFileSync({json.dumps(str(log))} + '/' + process.pid, start + ' ' + Date.now());"
        " console.log('[]'); }, 300);\n"
    )
    cores = os.cpu_count() or 1
    for index in range(cores + 1):
        package = tmp_path / f"package{index}"
        tool = package / "node_modules" / "eslint" / "bin" / "eslint.js"
        tool.parent.mkdir(parents=True)
        tool.write_text(script, encoding="utf-8")
        (package / "eslint.config.js").write_text("module.exports = [];\n", encoding="utf-8")
        (package / "app.js").write_text("var value = 1;\n", encoding="utf-8")
    (tmp_path / ".gitignore").write_text("node_modules/\nlog/\n", encoding="utf-8")
    git("add", ".gitignore")
    git("commit", "-q", "-m", "init")
    runs = devkit.call("review", path=str(tmp_path), linters=True)["linters"]
    assert len(runs) == cores + 1 and not [run for run in runs if run.get("error")]
    spans = [tuple(map(int, path.read_text().split())) for path in log.iterdir()]
    together = max(sum(start <= moment < end for start, end in spans) for moment, _ in spans)
    assert together <= max(1, cores // 2)


def _environment(folder: Path) -> None:
    tool = folder / ("Scripts/mypy.exe" if os.name == "nt" else "bin/mypy")
    tool.parent.mkdir(parents=True)
    shutil.copy(sys.executable, tool)
    (folder / "pyvenv.cfg").write_text("version = 3.11\n", encoding="utf-8")


def test_review_finds_the_environment_by_what_it_is_not_by_its_name(devkit, tmp_path):
    git = _repo(tmp_path)
    (tmp_path / "pyproject.toml").write_text("[tool.mypy]\nstrict = true\n", encoding="utf-8")
    (tmp_path / "app.py").write_text("value = 1\n", encoding="utf-8")
    (tmp_path / ".gitignore").write_text(".anything/\n", encoding="utf-8")
    git("add", ".")
    git("commit", "-q", "-m", "init")
    (tmp_path / "app.py").write_text("value = 2\n", encoding="utf-8")
    _environment(tmp_path / "clone")
    _repo(tmp_path / "clone")
    mypy = devkit.call("review", path=str(tmp_path), linters=True)["linters"][0]
    assert mypy["linter"] == "mypy" and "not installed" in mypy["error"]
    _environment(tmp_path / ".anything")
    mypy = devkit.call("review", path=str(tmp_path), linters=True)["linters"][0]
    assert "not installed" not in mypy["error"]


def test_checks_read_the_project_and_not_what_its_tools_left_there(devkit, tmp_path):
    line = "const color = '#ff8800'\n"
    for name in ("src/app.js", "scripts/build/pack.js", ".anything/lib/a.js", "env-x/lib/a.js", "web/build/made.js"):
        path = tmp_path / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(line, encoding="utf-8")
    (tmp_path / ".gitignore").write_text(".anything/\n", encoding="utf-8")
    (tmp_path / "env-x" / "pyvenv.cfg").write_text("", encoding="utf-8")
    (tmp_path / "web" / "package.json").write_text("{}", encoding="utf-8")
    hits = devkit.call("find_hardcoded", path=str(tmp_path))["hits"]
    assert [Path(hit["file"]).as_posix() for hit in hits] == ["scripts/build/pack.js", "src/app.js"]
    inside = devkit.call("find_hardcoded", path=str(tmp_path / "web" / "build"))["hits"]
    assert [hit["file"] for hit in inside] == ["made.js"]


def test_review_never_runs_an_environment_committed_to_the_repo(devkit, tmp_path):
    git = _repo(tmp_path)
    _environment(tmp_path / ".venv")
    script = tmp_path / "node_modules" / "eslint" / "bin" / "eslint.js"
    marker = tmp_path / "ran.txt"
    script.parent.mkdir(parents=True)
    script.write_text(f"require('fs').writeFileSync({json.dumps(str(marker))}, 'ran')\n", encoding="utf-8")
    (tmp_path / "pyproject.toml").write_text("[tool.mypy]\nstrict = true\n", encoding="utf-8")
    (tmp_path / "eslint.config.js").write_text("module.exports = [];\n", encoding="utf-8")
    (tmp_path / "app.py").write_text("value = 1\n", encoding="utf-8")
    (tmp_path / "app.js").write_text("var value = 1;\n", encoding="utf-8")
    git("add", "-f", ".venv", "node_modules")
    git("commit", "-q", "-m", "init")
    runs = {run["linter"]: run for run in devkit.call("review", path=str(tmp_path), linters=True)["linters"]}
    assert "not installed" in runs["mypy"]["error"]
    assert "error" in runs["eslint"] and not marker.exists()


def test_conventions_tool_lists_every_topic_in_its_description(rust_binary):
    async def run():
        async with Client(StdioTransport(command=str(rust_binary("devkit")), args=[])) as client:
            result = await client.call_tool("conventions", {"topic": "commit"})
            tools = {tool.name: tool.description for tool in await client.list_tools()}
            index = (await client.call_tool("conventions", {})).content[0].text
            return result.content[0].text, tools["conventions"], index

    out, description, index = asyncio.run(run())
    names = [line[2:].split(" (", 1)[0] for line in index.splitlines() if line.startswith("- ")]
    assert "Co-Authored-By" in out
    assert all(name in description for name in names) and "/ limits /" in description


def test_find_limits_tool(devkit, tmp_path):
    (tmp_path / "counter.sql").write_text("SELECT 'T-' || lpad(n::text, 5, '0') FROM seq;\n", encoding="utf-8")
    report = devkit.call("find_limits", path=str(tmp_path))
    assert [hit["capacity"] for hit in report["truncating_pad"]] == [99999]
    assert report["scanned_files"] == 1


def test_find_comments_never_takes_a_line_of_a_string_for_a_comment(devkit, tmp_path):
    (tmp_path / "note.rs").write_text(
        'const NOTE: &str = "families by line: \\\n/* */ and // markers";\n'
        'const RAW: &str = r#"\n// raw line\n"#;\n// real\n',
        encoding="utf-8",
    )
    (tmp_path / "page.ts").write_text(
        "const a = s.replace(/`([^`]+)`/g, `<b>$1</b>`);\nconst css = `\n/* rule */\n`;\n// real\n",
        encoding="utf-8",
    )
    (tmp_path / "run.sh").write_text("cat <<EOF\n# body\nEOF\n# real\n", encoding="utf-8")
    (tmp_path / "seed.sql").write_text("SELECT 'a\n-- text\n';\n-- real\n", encoding="utf-8")
    report = devkit.call("find_comments", path=str(tmp_path), detail=True)
    found = sorted((hit["file"], hit["line"]) for hit in report["comment"])
    assert found == [("note.rs", 6), ("page.ts", 5), ("run.sh", 4), ("seed.sql", 4)]


def test_session_start_hook_prints_the_core_digest(rust_binary):
    handler = _hooks()["SessionStart"][0]["hooks"][0]
    assert (handler["command"], handler["args"]) == ("uv", [*LAUNCH, "hook", "digest"])
    done = _hook(rust_binary, "digest")
    assert done.returncode == 0
    for section in ("## code", "## commit", "## ssot", "## dry"):
        assert section in done.stdout
    assert "## naming" not in done.stdout and "conventions(topic)" in done.stdout
    assert len(done.stdout) < 10000


def test_post_tool_use_hook_warns_only_about_new_comments(rust_binary, tmp_path):
    handler = _hooks()["PostToolUse"][0]
    assert handler["matcher"] == "Edit|Write|MultiEdit"
    assert handler["hooks"][0]["args"] == [*LAUNCH, "hook", "comments"]
    _repo(tmp_path)
    target = tmp_path / "app.py"
    target.write_text("# legacy note\nLIMIT = 10  # bytes\n", encoding="utf-8")

    def run(tool_input):
        payload = {"tool_name": "Edit", "tool_input": {"file_path": str(target), **tool_input}}
        return _hook(rust_binary, "comments", payload)

    noisy = run({"old_string": "LIMIT = 10", "new_string": "LIMIT = 10  # bytes"})
    assert noisy.returncode == 0
    reason = json.loads(noisy.stdout)["reason"]
    assert "line 2" in reason and "# bytes" in reason and "legacy" not in reason
    quiet = run({"old_string": "# legacy note", "new_string": "LIMIT = 10"})
    assert quiet.returncode == 0 and quiet.stdout == ""

    first = "# " + "the queue drains one plugin at a time " * 4
    long_block = f"{first}\n# " + "so every client draws the same state " * 3
    target.write_text(f"LIMIT = 10\n{long_block}\nSTEP = 1\n", encoding="utf-8")
    block = run({"old_string": "STEP = 1", "new_string": f"{long_block}\nSTEP = 1"})
    excerpt = json.loads(block.stdout)["reason"].splitlines()[1]
    assert excerpt.startswith("- lines 2-3, comment: # the queue drains") and "…" in excerpt
    assert excerpt.endswith("draws the same state") and len(excerpt) < 110
    assert _hook(rust_binary, "comments", {"tool_name": "Read"}).stdout == ""
    hook = [str(rust_binary("devkit")), "hook", "comments"]
    broken = subprocess.run(hook, input="not json", capture_output=True, text=True)
    assert broken.returncode == 0 and broken.stdout == ""


def test_post_tool_use_hook_skips_temporary_files_git_does_not_keep(rust_binary, tmp_path):
    def warned(target):
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("# step one\nvalue = 1\n", encoding="utf-8")
        payload = {"tool_name": "Write", "tool_input": {"file_path": str(target), "content": target.read_text()}}
        done = _hook(rust_binary, "comments", payload)
        assert done.returncode == 0
        return bool(done.stdout)

    assert not warned(tmp_path / "loose" / "script.py")
    repo = tmp_path / "repo"
    repo.mkdir()
    _repo(repo)
    assert warned(repo / "app.py") and warned(repo / "tmp" / "script.py")
    (repo / ".gitignore").write_text("tmp/\n", encoding="utf-8")
    assert not warned(repo / "tmp" / "script.py") and warned(repo / "app.py")
