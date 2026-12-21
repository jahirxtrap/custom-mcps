from __future__ import annotations

import json
import re

import pytest
from PIL import Image

TOOLS = [
    "animate", "check", "compare", "from_grid", "palette", "patch", "pixel_guide", "preview", "render_sprite",
    "search_reference", "to_grid",
]


@pytest.fixture(scope="module")
def pixelart(rust_server):
    return rust_server("pixelart")


def _render(pixelart, tmp_path, spec, name="sprite.png"):
    out = tmp_path / name
    result = pixelart.result("render_sprite", spec=json.dumps({**spec, "out": str(out)}), out_dir=str(tmp_path))
    assert not result.is_error, result.content[0].text
    return out, result


def test_pixelart_registers_its_tools(pixelart):
    assert pixelart.tools() == TOOLS


def test_render_sprite_outlines_mirrors_and_reports_its_preview(pixelart, tmp_path):
    spec = {"size": 8, "layers": [{"shape": {"rect": [2, 2, 3, 5]}, "fill": {"color": "#c83232"}}],
            "outline": "#101010", "symmetry": True}
    out, result = _render(pixelart, tmp_path, spec)
    image, line = result.content
    assert image.type == "image"
    found = re.fullmatch(r"path=(.+) mime=image/png size=8x8 colors=2 preview=(.+)", line.text)
    assert found and found.group(1) == str(out)
    assert Image.open(found.group(2)).size == (8 * 64 + 16, 8 * 64 + 16)
    picture = Image.open(out).convert("RGBA")
    assert picture.getpixel((2, 3)) == picture.getpixel((5, 3)) == (200, 50, 50, 255)
    assert picture.getpixel((1, 1)) == (16, 16, 16, 255)


def test_to_grid_reads_back_hex_and_index(pixelart, tmp_path):
    out, _ = _render(pixelart, tmp_path, {"size": 8, "layers": [{"shape": {"rect": [3, 3, 4, 4]},
                                                                  "fill": {"color": "#0a141e"}}]})
    payload = pixelart.call("to_grid", path=str(out))
    assert payload["size"] == 8 and payload["grid"][3][3] == "#0a141e" and payload["grid"][0][0] is None
    indexed = pixelart.call("to_grid", path=str(out), fmt="index")
    assert indexed["palette"] == {"a": "#0a141e"} and indexed["grid"][3][3] == "a" and indexed["grid"][0][0] == "."


def test_from_grid_takes_symbols_with_a_palette(pixelart, tmp_path):
    out = tmp_path / "grid.png"
    result = pixelart.result("from_grid", grid=json.dumps(["a.", ".a"]), size=2, out=str(out),
                             palette=json.dumps({"a": "#ffffff"}), out_dir=str(tmp_path))
    assert not result.is_error
    picture = Image.open(out).convert("RGBA")
    assert picture.getpixel((0, 0)) == (255, 255, 255, 255) and picture.getpixel((1, 0))[3] == 0


def test_check_flags_edges_budget_and_passes_a_clean_sprite(pixelart, tmp_path):
    ramp = {"ramp": {"base": "#3060a0", "steps": 5}}
    block, _ = _render(pixelart, tmp_path, {"size": 16, "layers": [{"shape": {"rect": [0, 0, 15, 15]}, "fill": ramp}]})
    report = pixelart.call("check", path=str(block))
    assert "left" in report["edge_contact"] and report["ok"] is False
    clean, _ = _render(pixelart, tmp_path, {"size": 16, "layers": [{"shape": {"rect": [4, 4, 11, 11]},
                                                                    "fill": {"color": "#3060a0"}}],
                                             "outline": "#101820"}, "clean.png")
    report = pixelart.call("check", path=str(clean))
    assert report["edge_contact"] == [] and report["antialiased_pixels"] == 0 and report["ok"] is True


def test_palette_generates_ramps_and_inspects_a_file(pixelart, tmp_path):
    ramp = pixelart.call("palette", base="#c83c28", kind="art", steps=5)["ramp"]
    assert ramp == ["#612119", "#942f21", "#cd3d29", "#ff4c2f", "#ff5a35"]
    gray = pixelart.call("palette", base="#000000", kind="gray", steps=3)["ramp"]
    assert gray == ["#202020", "#878787", "#eeeeee"]
    out, _ = _render(pixelart, tmp_path, {"size": 16, "layers": [{"shape": {"rect": [4, 4, 11, 11]},
                                                                  "fill": {"color": "#3060a0"}}]})
    report = pixelart.call("palette", path=str(out))
    assert report == {"size": [16, 16], "count": 1, "budget": [8, 12], "within_budget": True,
                      "colors": {"#3060a0": 64}}
    assert pixelart.result("palette").is_error


def test_preview_lays_images_out_on_a_checkerboard(pixelart, tmp_path):
    first, _ = _render(pixelart, tmp_path, {"size": 8, "layers": [{"shape": {"rect": [2, 2, 5, 5]},
                                                                   "fill": {"color": "#ff0000"}}]}, "a.png")
    second, _ = _render(pixelart, tmp_path, {"size": 16, "layers": [{"shape": {"disc": [8, 8, 5]},
                                                                    "fill": {"color": "#00ff00"}}]}, "b.png")
    result = pixelart.result("preview", paths=[str(first), str(second)], scale=10, out_dir=str(tmp_path))
    found = re.fullmatch(r"path=(.+) mime=image/png size=(\d+)x(\d+) sources=2", result.content[1].text)
    assert found and (int(found.group(2)), int(found.group(3))) == (160 + 16, 2 * (160 + 8) + 8)
    montage = Image.open(found.group(1)).convert("RGBA")
    assert montage.getpixel((8 + 40 + 25, 8 + 40 + 25)) == (255, 0, 0, 255)
    assert montage.getpixel((8 + 2, 8 + 2)) == (94, 94, 108, 255)


def test_patch_edits_rows_with_the_index_palette_and_compare_counts_the_change(pixelart, tmp_path):
    source, _ = _render(pixelart, tmp_path, {"size": 8, "layers": [{"shape": {"rect": [2, 2, 5, 5]},
                                                                    "fill": {"color": "#204060"}}]})
    patched = tmp_path / "patched.png"
    result = pixelart.result("patch", path=str(source), edits=json.dumps([[0, 0, "a."], [3, 3, " ."]]),
                             out=str(patched), out_dir=str(tmp_path))
    assert re.match(r"path=.+ mime=image/png changed=2 preview=", result.content[1].text)
    picture = Image.open(patched).convert("RGBA")
    assert picture.getpixel((0, 0)) == (32, 64, 96, 255) and picture.getpixel((4, 3))[3] == 0
    assert picture.getpixel((3, 3)) == (32, 64, 96, 255)
    assert Image.open(source).convert("RGBA").getpixel((4, 3)) == (32, 64, 96, 255)
    unknown = pixelart.result("patch", path=str(source), edits=json.dumps([[0, 0, "z"]]), out=str(patched))
    assert unknown.is_error and "'z' is not in the palette" in unknown.content[0].text
    pairs = json.loads(pixelart.result("compare", before=[str(source)], after=[str(patched)],
                                       out_dir=str(tmp_path)).content[2].text)["pairs"]
    assert pairs[0]["changed_pixels"] == 2
    assert (pairs[0]["before"]["bbox"], pairs[0]["after"]["bbox"]) == ([2, 2, 5, 5], [0, 0, 5, 5])


def test_preview_lists_a_folder_and_animate_writes_a_looping_gif(pixelart, tmp_path):
    def frame(x):
        layer = {"shape": {"rect": [x, 2, x + 2, 5]}, "fill": {"color": "#ff0000"}}
        return _render(pixelart, tmp_path, {"size": 8, "layers": [layer]}, f"frames/f{x}.png")[0]

    frames = [frame(1), frame(3)]
    shown = pixelart.result("preview", folder=str(tmp_path / "frames"), out_dir=str(tmp_path))
    listing = json.loads(shown.content[2].text)
    assert [sprite["content"] for sprite in listing["sprites"]] == [[3, 4], [3, 4]]
    result = pixelart.result("animate", frames=[str(frame) for frame in frames], fps=4, scale=4,
                             out=str(tmp_path / "walk.gif"))
    assert result.content[0].mime_type == "image/gif"
    animation = Image.open(tmp_path / "walk.gif")
    assert (animation.n_frames, animation.size, animation.info["duration"]) == (2, (32, 32), 250)


def test_guide_and_reference_brief(pixelart):
    assert "pixel-art-sprites" in pixelart.call("pixel_guide")
    assert "aim for 8-12" in pixelart.call("pixel_guide", size=16)
    brief = pixelart.call("search_reference", subject="fox", size=32, kind="creature")
    assert "fox animal reference photo" in brief["queries"] and "fox pixel art 32x32" in brief["queries"]
    assert brief["color_budget"] == [12, 16]


def test_bad_specs_are_errors(pixelart, tmp_path):
    for spec in ({"size": 0}, {"layers": [{"fill": {"color": "#fff"}}]}, {"layers": [{"shape": {"circle": 1}}]}):
        assert pixelart.result("render_sprite", spec=json.dumps({**spec, "out": str(tmp_path / "x.png")})).is_error
