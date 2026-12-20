from __future__ import annotations

import asyncio
import json
import subprocess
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
        "find_inconsistent", "find_limits",
    ]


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
