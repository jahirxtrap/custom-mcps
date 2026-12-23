"""Graphic organizers as native PowerPoint shapes, laid out by the server's own binary."""
from __future__ import annotations

import json
import subprocess
from typing import Any

from pptx.dml.color import RGBColor
from pptx.enum.shapes import MSO_CONNECTOR, MSO_SHAPE
from pptx.enum.text import MSO_ANCHOR, MSO_AUTO_SIZE, PP_ALIGN
from pptx.oxml.ns import qn
from pptx.oxml.xmlchemy import OxmlElement
from pptx.util import Emu, Inches, Pt

_COMMAND = "organizers"
_FORMS = {"rect": MSO_SHAPE.RECTANGLE, "round": MSO_SHAPE.ROUNDED_RECTANGLE, "ellipse": MSO_SHAPE.OVAL}
_ALIGN = {"left": PP_ALIGN.LEFT, "center": PP_ALIGN.CENTER, "right": PP_ALIGN.RIGHT}
_ANCHOR = {"top": MSO_ANCHOR.TOP, "middle": MSO_ANCHOR.MIDDLE}
_ROUND_INSET = 0.29289
_BULLET = 1.05
_GAP = 0.3
_WHOLE = 100_000


def lay_out(command: str, deck: dict[str, Any], wanted: list[tuple[dict[str, Any], tuple[int, ...]]]) -> list[Any]:
    organizers = [{"organizer": spec, "area": [Emu(side).inches for side in box]} for spec, box in wanted]
    request = json.dumps({"deck": deck, "organizers": organizers}).encode("utf-8")
    answer = subprocess.run([command, _COMMAND], input=request, capture_output=True, check=True)
    return json.loads(answer.stdout)


def _color(value: str) -> RGBColor:
    return RGBColor.from_string(value)


def _add(parent: Any, tag: str, **attributes: str) -> None:
    element = OxmlElement(tag)
    for name, value in attributes.items():
        element.set(name, value)
    parent.append(element)


def set_alpha(fill: Any, alpha: float) -> None:
    _add(fill._xPr.find(qn("a:solidFill"))[0], "a:alpha", val=str(round(alpha * _WHOLE)))


def _indent(paragraph: Any, room: int) -> Any:
    properties = paragraph._p.get_or_add_pPr()
    properties.set("marL", str(room))
    properties.set("indent", str(-room))
    return properties


def _bullet(paragraph: Any, size: float) -> None:
    properties = _indent(paragraph, Pt(size * _BULLET))
    _add(properties, "a:buFont", typeface="Arial")
    _add(properties, "a:buChar", char="\u2022")


def without_bullet(paragraph: Any) -> None:
    _add(_indent(paragraph, 0), "a:buNone")


def _fill_text(shape: Any, text: dict[str, Any], box: list[float], radius: float) -> None:
    frame = shape.text_frame
    left, top, width, height = text["frame"]
    inset = radius * _ROUND_INSET
    margins = (left - box[0], top - box[1], box[0] + box[2] - left - width, box[1] + box[3] - top - height)
    sides = [Inches(max(0.0, margin - inset)) for margin in margins]
    frame.margin_left, frame.margin_top, frame.margin_right, frame.margin_bottom = sides
    frame.word_wrap = True
    frame.auto_size = MSO_AUTO_SIZE.TEXT_TO_FIT_SHAPE
    frame.vertical_anchor = _ANCHOR[text["anchor"]]
    for index, para in enumerate(text["paras"]):
        paragraph = frame.paragraphs[0] if index == 0 else frame.add_paragraph()
        paragraph.alignment = _ALIGN[text["align"]]
        paragraph.line_spacing = 1.0
        paragraph.space_before = Pt(0)
        paragraph.space_after = Pt(text["size"] * _GAP if index < len(text["paras"]) - 1 else 0)
        if para["bullet"]:
            _bullet(paragraph, text["size"])
        run = paragraph.add_run()
        run.text = para["text"]
        run.font.size = Pt(text["size"])
        run.font.bold = para["bold"]
        run.font.color.rgb = _color(para["color"] or text["color"])


def _path(shapes: Any, points: list[list[float]], closed: bool) -> Any:
    places = [(Inches(x), Inches(y)) for x, y in points]
    builder = shapes.build_freeform(*places[0])
    builder.add_line_segments(places[1:], close=closed)
    return builder.convert_to_shape()


def _outline(shapes: Any, piece: dict[str, Any]) -> Any:
    form, box = piece["form"], [Inches(side) for side in piece["at"]]
    if form == "text":
        return shapes.add_textbox(*box)
    if form == "polygon":
        return _path(shapes, piece["shape"], closed=True)
    if form == "line":
        points = piece["shape"]
        if len(points) == 2:
            ends = [Inches(side) for point in points for side in point]
            return shapes.add_connector(MSO_CONNECTOR.STRAIGHT, *ends)
        return _path(shapes, points, closed=False)
    shape = shapes.add_shape(_FORMS[form], *box)
    if form == "round":
        shape.adjustments[0] = min(0.5, piece["shape"] / min(piece["at"][2:]))
    return shape


def _paint(shape: Any, piece: dict[str, Any]) -> None:
    style = shape._element.find(qn("p:style"))
    if style is not None:
        shape._element.remove(style)
    if piece["form"] != "line":
        if "fill" in piece:
            shape.fill.solid()
            shape.fill.fore_color.rgb = _color(piece["fill"])
            if piece["alpha"] < 1:
                set_alpha(shape.fill, piece["alpha"])
        else:
            shape.fill.background()
    elif len(piece["shape"]) > 2:
        shape.fill.background()
    if "stroke" not in piece:
        shape.line.fill.background()
        return
    shape.line.color.rgb = _color(piece["stroke"])
    shape.line.width = Pt(piece["weight"])
    if piece["arrow"]:
        _add(shape.line._get_or_add_ln(), "a:tailEnd", type="triangle")


def draw(slide: Any, laid: dict[str, Any]) -> None:
    groups: dict[int, Any] = {}
    for piece in laid["pieces"]:
        group = piece["group"]
        if group is not None and group not in groups:
            groups[group] = slide.shapes.add_group_shape()
        shape = _outline(slide.shapes if group is None else groups[group].shapes, piece)
        _paint(shape, piece)
        if "text" in piece:
            _fill_text(shape, piece["text"], piece["at"], piece["shape"] if piece["form"] == "round" else 0.0)
