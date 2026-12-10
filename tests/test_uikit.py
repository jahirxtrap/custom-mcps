from __future__ import annotations

import asyncio
import json

from fastmcp import Client
from uikit_mcp.server import mcp


def _call(name, args):
    async def run():
        async with Client(mcp) as client:
            result = await client.call_tool(name, args)
            return result.content[0].text

    return asyncio.run(run())


def test_uikit_registers_tools():
    async def run():
        async with Client(mcp) as client:
            return sorted(t.name for t in await client.list_tools())

    assert asyncio.run(run()) == [
        "bundle_mockup",
        "check_contrast",
        "check_mockup",
        "contrast",
        "design_guide",
        "find_pairs",
        "read_tokens",
        "review_context",
    ]


def test_check_mockup_tool(tmp_path):
    app = tmp_path / "app"
    app.mkdir()
    (app / "tokens.css").write_text(":root { --surface: #15181e; --radius-md: 8px; }\n", encoding="utf-8")
    html = '<style>.card { background: var(--surface); border-radius: 7px; color: #c084fc; }</style>'
    report = json.loads(_call("check_mockup", {"mockup": html, "path": str(app)}))
    assert report["mockup"] == "inline"
    assert [item["value"] for item in report["findings"]["colors"]] == ["#c084fc"]
    assert report["findings"]["radius"] == [{"value": 7.0, "count": 1, "closest": 8.0}]
    assert "variables" not in report["findings"]
    assert "mockup" in _call("design_guide", {"topic": "mockup"})


def test_bundle_mockup_tool(tmp_path):
    (tmp_path / "style.css").write_text(".card { border-radius: 8px; }\n", encoding="utf-8")
    (tmp_path / "index.html").write_text('<link rel="stylesheet" href="style.css"><div class="card"></div>\n',
                                         encoding="utf-8")
    report = json.loads(_call("bundle_mockup", {"mockup": str(tmp_path / "index.html")}))
    assert report["written"] and report["verified"] and report["left"] == []
    bundled = (tmp_path / "index.bundle.html").read_text(encoding="utf-8")
    assert "<style>.card { border-radius: 8px; }" in bundled and "style.css" not in bundled


def test_review_context_tool(tmp_path):
    (tmp_path / "Panel.tsx").write_text(
        "<Button onPress={() => deleteItem(id)}>x</Button>\n", encoding="utf-8"
    )
    report = json.loads(_call("review_context", {"path": str(tmp_path)}))
    assert report["signals"]["destructive_without_confirm"]["count"] == 1
    assert report["total"] >= 1


def test_contrast_tool():
    report = json.loads(_call("contrast", {"front": "#000000", "back": "#ffffff"}))
    assert report["ratio"] == 21.0
    assert report["aa_text"] is True


def test_design_guide_tool():
    assert "Nielsen" in _call("design_guide", {"topic": "heuristics"})


def test_check_contrast_tool(tmp_path):
    theme = tmp_path / "dark.json"
    theme.write_text(
        json.dumps({"kind": "dark", "colors": {
            "background": "#0a0a0a", "surface": "#15181e",
            "on-surface": "#2a2f38", "text": "#f4f6f8"}}),
        encoding="utf-8",
    )
    report = json.loads(_call("check_contrast", {"path": str(theme)}))
    assert report["all_pass"] is False
    assert report["report"]["dark"]["failing"] == 1


def test_read_tokens_tool(tmp_path):
    theme = tmp_path / "light.json"
    theme.write_text(
        json.dumps({"kind": "light", "colors": {"surface": "#ffffff", "text": "#111111"}}),
        encoding="utf-8",
    )
    report = json.loads(_call("read_tokens", {"path": str(theme)}))
    assert "light" in report["themes"]
