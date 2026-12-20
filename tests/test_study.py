from __future__ import annotations

import asyncio
import json

from fastmcp import Client
from study_mcp.server import mcp


def test_study_registers_tools():
    async def run():
        async with Client(mcp) as client:
            return sorted(t.name for t in await client.list_tools())

    assert asyncio.run(run()) == [
        "area_add",
        "burstiness",
        "check_links",
        "cite",
        "concept_map",
        "final_check",
        "grammar_check",
        "image_search",
        "reference_add",
        "render_document",
        "study_guide",
        "template_inspect",
        "to_pdf",
        "toolkit",
        "workspace_init",
        "workspace_status",
        "writing_check",
    ]


def test_writing_check_tool():
    async def run():
        async with Client(mcp) as client:
            result = await client.call_tool("writing_check", {"text": "We delve into the topic."})
            return json.loads(result.content[0].text)

    report = asyncio.run(run())
    assert report["score"] < 100


def test_image_search_tool():
    async def run():
        async with Client(mcp) as client:
            result = await client.call_tool("image_search", {"subject": "Roman aqueduct", "kind": "photo"})
            return json.loads(result.content[0].text)

    brief = asyncio.run(run())
    assert brief["subject"] == "Roman aqueduct"
    assert any(p["name"] == "Wikimedia Commons" for p in brief["providers"])
    assert "AI" in brief["decision"]


def test_render_document_tool(tmp_path):
    async def run():
        async with Client(mcp) as client:
            spec = json.dumps({
                "format": "slides",
                "title": "Deck",
                "slides": [{"layout": "cover", "title": "Deck"},
                           {"layout": "bullets", "title": "Points", "items": ["one", "two"]}],
            })
            result = await client.call_tool("render_document", {"spec": spec, "out_dir": str(tmp_path)})
            return json.loads(result.content[0].text)

    info = asyncio.run(run())
    assert info["format"] == "slides"
    assert info["pages"] == 2
    assert info["path"].endswith(".pdf")


def test_concept_map_tool_returns_image(tmp_path):
    async def run():
        async with Client(mcp) as client:
            spec = json.dumps({"central": "Topic", "branches": [{"label": "A", "items": ["x"]}]})
            result = await client.call_tool("concept_map", {"spec": spec, "out_dir": str(tmp_path)})
            return result.content

    content = asyncio.run(run())
    kinds = {getattr(part, "type", None) for part in content}
    assert "image" in kinds


def test_check_links_tool(monkeypatch):
    from studykit import links

    monkeypatch.setattr(links, "_status", lambda url: {"status": 404, "type": "text/html", "final": url})
    monkeypatch.setattr(links, "_capture", lambda url: {"archive": None})

    async def run():
        async with Client(mcp) as client:
            result = await client.call_tool("check_links", {"text": "Ver https://nowhere.example/x."})
            return result.content[0].text

    report = json.loads(asyncio.run(run()))
    assert report["ok"] == 0 and report["failing"][0]["status"] == 404
    assert report["failing"][0]["url"] == "https://nowhere.example/x"
