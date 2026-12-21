from __future__ import annotations

import json
import re

import pytest
from PIL import Image

TOOLS = ["check", "design_guide", "godot_def", "render_preview", "search_reference"]
HOUSE = {
    "type": "building",
    "footprint": [6, 5],
    "storeys": 2,
    "storey_height": 3.0,
    "roof": {"type": "gable", "height": 1.6},
    "openings": {"door": {"side": "south", "width": 1.8}, "windows": {"grid": [3, 1]}},
    "palette": {"wall": "#b8a884", "roof": "#7a3b2a"},
}


@pytest.fixture(scope="module")
def buildkit(rust_server):
    return rust_server("buildkit")


def test_buildkit_registers_its_tools(buildkit):
    assert buildkit.tools() == TOOLS


def test_render_preview_draws_iso_and_silhouette(buildkit, tmp_path):
    for view in ("iso", "silhouette"):
        out = tmp_path / f"{view}.png"
        result = buildkit.result("render_preview", spec=json.dumps({**HOUSE, "out": str(out)}), view=view)
        image, line = result.content
        assert image.type == "image" and not result.is_error
        assert re.fullmatch(rf"path={re.escape(str(out))} mime=image/png size=320x320 view={view}", line.text)
        picture = Image.open(out)
        assert picture.size == (320, 320) and picture.getextrema()[3] == (0, 255)
    colors = {color[:3] for _, color in Image.open(tmp_path / "silhouette.png").getcolors() if color[3]}
    assert colors == {(0, 0, 0)}


def test_check_flags_the_door_and_the_palette(buildkit):
    assert buildkit.call("check", spec=json.dumps(HOUSE))["ok"] is True
    report = buildkit.call("check", spec=json.dumps({**HOUSE, "openings": {"door": {"side": "south", "width": 9.0}}}))
    assert report["ok"] is False and report["issues"] == ["door width 9.0 m does not fit the south wall (6.0 m)"]
    parts = [{"box": [1, 1, 1], "at": [index, 0, 0], "color": f"#{index:02x}0000"} for index in range(6)]
    assert "6 colors" in buildkit.call("check", spec=json.dumps({"type": "group", "parts": parts}))["issues"][0]


def test_groups_take_round_and_ball_parts_turned_repeated_and_mirrored(buildkit, tmp_path):
    parts = [
        {"round": {"radius": 0.25, "height": 2, "sides": 6}, "at": [2, 0, 0], "radial": {"count": 4}},
        {"round": {"radius": [1.2, 0.8], "height": 1.4, "sides": 5, "taper": 0}, "at": [0, 0, 0]},
        {"ball": {"radius": [0.6, 0.4, 0.6], "sides": 6, "rings": 3}, "at": [1, 0.6, 1], "mirror": ["x", "z"]},
        {"box": [0.5, 0.5, 0.5], "at": [-2, 0.25, -2], "repeat": {"count": 3, "step": [2, 0, 0]}},
        {"box": [0.5, 0.5, 0.5], "at": [0, 0.25, 2], "rotate": 45},
    ]
    spec = {"type": "group", "parts": parts}
    rendered = buildkit.result("render_preview", spec=json.dumps({**spec, "out": str(tmp_path / "set.png")}))
    assert not rendered.is_error and Image.open(tmp_path / "set.png").getextrema()[3] == (0, 255)
    built = buildkit.call("godot_def", spec=json.dumps(spec))["def"]["parts"]
    boxes = [part for part in built if "box" in part]
    assert [box["at"] for box in boxes] == [[-2.0, 0.25, -2.0], [0.0, 0.25, -2.0], [2.0, 0.25, -2.0]]
    column, cone, ball, turned = 6 * 4, 5 * 2, 6 + 6 * 2 + 6, 12
    assert len(built) - len(boxes) == 4 * column + cone + 4 * ball + turned
    bad = buildkit.result("render_preview", spec=json.dumps({"type": "group", "parts": [{**parts[0], "mirror": "w"}]}))
    assert bad.is_error and "mirror axis" in bad.content[0].text


def test_godot_def_hands_a_building_or_primitives(buildkit):
    house = buildkit.call("godot_def", spec=json.dumps({"type": "building", "footprint": [6, 5], "door": "north"}))
    assert house["format"] == "house_builder"
    assert house["def"] == {"size": [6.0, 5.0], "height": 3.0, "roof_height": 1.6, "wall_color": "#b8a884",
                            "roof_color": "#7a3b2a", "door": "north"}
    parts = [{"box": [1, 2, 1], "at": [0, 1, 0]}]
    group = buildkit.call("godot_def", spec=json.dumps({"type": "group", "parts": parts}))
    assert group["format"] == "primitives" and "FormBuilder" in group["gdscript"]
    assert group["def"]["parts"] == [{"box": [1.0, 2.0, 1.0], "at": [0.0, 1.0, 0.0], "color": "#888888"}]


def test_compile_counts_boxes_and_roof_triangles(buildkit):
    assert buildkit.call("check", spec=json.dumps(HOUSE))["primitive_count"] == 18
    tree = {"type": "tree", "trunk": {"height": 2.0}, "foliage": [{"shape": "cone"}, {"shape": "box"}]}
    assert buildkit.call("check", spec=json.dumps(tree))["primitive_count"] == 6
    assert "unknown spec type 'castle'" in buildkit.call("check", spec=json.dumps({"type": "castle"}))


def test_guide_and_reference(buildkit):
    assert "blockout" in buildkit.call("design_guide", topic="method").lower()
    assert "silhouette" in buildkit.call("design_guide").lower()
    brief = buildkit.call("search_reference", subject="watchtower", kind="building")
    assert any("floor plan" in query for query in brief["queries"]) and brief["look_for"]
