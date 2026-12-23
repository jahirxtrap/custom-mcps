"""The look of a template whose design is drawn on its sample slides, worn by the new slides."""
from __future__ import annotations

from copy import deepcopy
from dataclasses import dataclass
from typing import Any

from pptx.dml.color import RGBColor
from pptx.enum.shapes import MSO_SHAPE_TYPE
from pptx.enum.text import MSO_ANCHOR
from pptx.oxml.ns import qn
from pptx.util import Cm, Pt

Box = tuple[int, int, int, int]

BACK = 2
LOOK_KEYS = {"sample", "title_cm", "title_color", "title_size", "body_cm", "text_color", "background"}
_DEFAULT = "default"
_RELATION = qn("r:id").removesuffix("id")
_SLIDE_RELATION = "/slide"
_COVERS = 0.9


@dataclass(frozen=True)
class Look:
    art: Any = None
    title: Box | None = None
    title_color: str = ""
    title_size: float = 0
    body: Box | None = None
    text_color: str = ""
    background: str = ""


def full_picture(slide: Any, presentation: Any) -> bool:
    least = presentation.slide_width * presentation.slide_height * _COVERS
    return any(
        shape.shape_type == MSO_SHAPE_TYPE.PICTURE and shape.width * shape.height >= least for shape in slide.shapes
    )


def _box(name: str, value: Any) -> Box | None:
    if not value:
        return None
    if not isinstance(value, list) or len(value) != 4:
        raise ValueError(f"looks.{name} is [left, top, width, height] in cm")
    left, top, width, height = (int(Cm(float(side))) for side in value)
    return left, top, width, height


def _read(name: str, given: dict[str, Any], samples: list[Any]) -> Look:
    number = given.get("sample")
    if number is not None and not 1 <= int(number) <= len(samples):
        raise ValueError(f"looks.{name}.sample is a slide of the template, from 1 to {len(samples)}")
    return Look(
        art=samples[int(number) - 1] if number is not None else None,
        title=_box(f"{name}.title_cm", given.get("title_cm")),
        title_color=str(given.get("title_color") or ""),
        title_size=float(given.get("title_size") or 0),
        body=_box(f"{name}.body_cm", given.get("body_cm")),
        text_color=str(given.get("text_color") or ""),
        background=str(given.get("background") or ""),
    )


def read_looks(given: dict[str, Any], samples: list[Any]) -> dict[str, Look]:
    return {name.lower(): _read(name, dict(look), samples) for name, look in given.items()}


def look_of(looks: dict[str, Look], layout: Any) -> Look:
    return looks.get(str(layout).lower()) or looks.get(_DEFAULT) or Look()


def _carry(element: Any, source: Any, target: Any) -> None:
    for node in list(element.iter()):
        for name, value in list(node.attrib.items()):
            if not name.startswith(_RELATION) or value not in source.rels:
                continue
            relation = source.rels[value]
            if relation.reltype.endswith(_SLIDE_RELATION):
                node.getparent().remove(node)
                break
            aim = relation.target_ref if relation.is_external else relation.target_part
            node.set(name, target.relate_to(aim, relation.reltype, relation.is_external))


def wear(slide: Any, art: Any) -> int:
    tree = slide.shapes._spTree
    drawn = [shape._element for shape in art.shapes if not shape.is_placeholder]
    for place, element in enumerate(drawn):
        copied = deepcopy(element)
        _carry(copied, art.part, slide.part)
        for node in copied.iter(qn("p:cNvPr")):
            node.set("id", str(slide.shapes._next_shape_id))
        tree.insert(BACK + place, copied)
    ground = art._element.cSld.find(qn("p:bg"))
    if ground is not None:
        copied = deepcopy(ground)
        _carry(copied, art.part, slide.part)
        slide._element.cSld.insert(0, copied)
    return len(drawn)


def color_of(value: str) -> RGBColor:
    return RGBColor.from_string(value.lstrip("#").upper())


def write_in(frame: Any, color: str, size: float = 0) -> None:
    for run in (run for paragraph in frame.paragraphs for run in paragraph.runs):
        if color:
            run.font.color.rgb = color_of(color)
        if size:
            run.font.size = Pt(size)


def set_title(shape: Any, look: Look) -> None:
    if look.title is not None:
        shape.left, shape.top, shape.width, shape.height = look.title
        shape.text_frame.vertical_anchor = MSO_ANCHOR.MIDDLE
    write_in(shape.text_frame, look.title_color, look.title_size)
