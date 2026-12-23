"""Editable PowerPoint decks from a spec, on an institution's template layouts or the default ones."""
from __future__ import annotations

from pathlib import Path
from typing import Any

from pptx import Presentation
from pptx.enum.dml import MSO_THEME_COLOR
from pptx.enum.shapes import MSO_SHAPE, PP_PLACEHOLDER
from pptx.oxml.ns import qn
from pptx.util import Inches

from .look import BACK, LOOK_KEYS, Box, Look, color_of, look_of, read_looks, set_title, wear, write_in
from .organizer import draw, lay_out, set_alpha, without_bullet
from .tables import cells, has_table, unused
from .word import substitution

_WIDE = (Inches(13.333), Inches(7.5))
_SIDES = ("left", "right", "background")
_PHOTO = 0.36
_TEXT = 0.32
_BETWEEN = 0.025
_ROW = Inches(0.55)
_VEIL = 0.84
_RUN_TEXT = qn("a:t")
_PARAGRAPH = qn("a:p")
_LAYOUT_TYPES = {
    "cover": ("title",),
    "bullets": ("obj",),
    "section": ("secHead",),
    "two": ("twoObj", "twoTxTwoObj"),
    "image": ("picTx", "titleOnly"),
    "table": ("titleOnly", "obj"),
    "closing": ("title", "secHead"),
    "blank": ("blank",),
}
_SLIDE_KEYS = {
    "layout", "title", "subtitle", "items", "text", "image", "image_side", "table", "header", "rows", "organizer",
    "notes",
}
_ALIASES = {
    "cover": ("title slide",),
    "bullets": ("title and content",),
    "section": ("section header",),
    "two": ("two content", "comparison"),
    "image": ("picture with caption", "title only"),
    "table": ("title only", "title and content"),
    "closing": ("title slide", "section header"),
    "blank": ("blank",),
}
_TITLES = {PP_PLACEHOLDER.TITLE, PP_PLACEHOLDER.CENTER_TITLE}
_BODIES = {PP_PLACEHOLDER.BODY, PP_PLACEHOLDER.OBJECT}
_CHROME = {PP_PLACEHOLDER.SLIDE_NUMBER, PP_PLACEHOLDER.FOOTER, PP_PLACEHOLDER.DATE}
_MARGIN = 0.05
_TOP = 0.22
_GAP = 0.03


def layouts_of(presentation: Any) -> list[dict[str, Any]]:
    described = []
    for index, layout in enumerate(presentation.slide_layouts):
        placeholders = [
            {"idx": shape.placeholder_format.idx, "type": shape.placeholder_format.type.name, "name": shape.name}
            for shape in layout.placeholders
        ]
        described.append({"index": index, "name": layout.name, "placeholders": placeholders})
    return described


def _layout(presentation: Any, wanted: Any) -> Any:
    layouts = list(presentation.slide_layouts)
    if isinstance(wanted, int) or (isinstance(wanted, str) and wanted.isdigit()):
        return layouts[int(wanted)]
    key = str(wanted).strip().lower()
    names = [layout.name.lower() for layout in layouts]
    if key in names:
        return layouts[names.index(key)]
    kinds = [layout._element.get("type") for layout in layouts]
    for kind in _LAYOUT_TYPES.get(key, ()):
        if kind in kinds:
            return layouts[kinds.index(kind)]
    for candidate in _ALIASES.get(key, ()):
        if candidate in names:
            return layouts[names.index(candidate)]
    for index, name in enumerate(names):
        if key and key in name:
            return layouts[index]
    raise ValueError(f"unknown layout '{wanted}'; this template has: {', '.join(layout.name for layout in layouts)}")


def _drop_slides(presentation: Any) -> int:
    ids = list(presentation.slides._sldIdLst)
    for slide_id in ids:
        presentation.part.drop_rel(slide_id.rId)
        presentation.slides._sldIdLst.remove(slide_id)
    return len(ids)


def _fill_body(frame: Any, slide: dict[str, Any]) -> None:
    items = slide.get("items", [])
    text = str(slide.get("text", "")).strip()
    frame.clear()
    first = True
    for item in items:
        level = int(item.get("level", 0)) if isinstance(item, dict) else 0
        body = str(item.get("text", "")) if isinstance(item, dict) else str(item)
        lead = str(item.get("lead", "")) if isinstance(item, dict) else ""
        paragraph = frame.paragraphs[0] if first else frame.add_paragraph()
        first = False
        paragraph.level = level
        if lead:
            paragraph.add_run().text = lead + " "
            paragraph.runs[-1].font.bold = True
        paragraph.add_run().text = body
    if text:
        paragraph = frame.paragraphs[0] if first else frame.add_paragraph()
        paragraph.text = text
        without_bullet(paragraph)


def _free_area(slide: Any, presentation: Any) -> Box:
    width, height = presentation.slide_width, presentation.slide_height
    title = slide.shapes.title
    top = title.top + title.height + int(height * _GAP) if title is not None else int(height * _TOP)
    return int(width * _MARGIN), top, int(width * (1 - 2 * _MARGIN)), int(height * (1 - _MARGIN)) - top


def _box(area: Any) -> Box:
    return area.left, area.top, area.width, area.height


def _union(boxes: list[Box]) -> Box:
    left, top = min(box[0] for box in boxes), min(box[1] for box in boxes)
    right, bottom = max(box[0] + box[2] for box in boxes), max(box[1] + box[3] for box in boxes)
    return left, top, right - left, bottom - top


def _split(box: Box, share: float, side: str) -> tuple[Box, Box]:
    left, top, width, height = box
    taken, between = int(width * share), int(width * _BETWEEN)
    rest = width - taken - between
    if side == "left":
        return (left, top, taken, height), (left + taken + between, top, rest, height)
    return (left + rest + between, top, taken, height), (left, top, rest, height)


def _places(wanted: list[str], boxes: list[Box], side: str, free: Box) -> dict[str, Box]:
    if len(boxes) >= len(wanted) and not side:
        return dict(zip(wanted, boxes, strict=False))
    zone = _union(boxes) if boxes else free
    places: dict[str, Box] = {}
    rest = list(wanted)
    if "image" in rest and len(rest) > 1:
        places["image"], zone = _split(zone, _PHOTO, side or "right")
        rest.remove("image")
    while len(rest) > 1:
        name = rest.pop(0)
        places[name], zone = _split(zone, _TEXT if name == "text" else 1 / (len(rest) + 1), "left")
    return {**places, **dict.fromkeys(rest, zone)}


def _picture(slide: Any, path: str, box: Box, fill: bool) -> Any:
    left, top, width, height = box
    picture = slide.shapes.add_picture(path, left, top)
    shape, room = picture.width / picture.height, width / height
    if fill:
        extra = (1 - room / shape) / 2 if shape > room else (1 - shape / room) / 2
        if shape > room:
            picture.crop_left = picture.crop_right = extra
        else:
            picture.crop_top = picture.crop_bottom = extra
        picture.width, picture.height = width, height
        return picture
    scale = min(width / picture.width, height / picture.height)
    picture.width, picture.height = int(picture.width * scale), int(picture.height * scale)
    picture.left, picture.top = left + (width - picture.width) // 2, top + (height - picture.height) // 2
    return picture


def _behind(presentation: Any, look: Look) -> Box:
    width, height = presentation.slide_width, presentation.slide_height
    if look.art is None or look.body is None:
        return 0, 0, width, height
    top = look.title[1] + look.title[3] if look.title else look.body[1]
    return 0, top, width, look.body[1] + look.body[3] - top


def _background(slide: Any, path: str, ground: str, box: Box, place: int) -> None:
    veil = slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, *box)
    veil.fill.solid()
    if ground:
        veil.fill.fore_color.rgb = color_of(ground)
    else:
        veil.fill.fore_color.theme_color = MSO_THEME_COLOR.BACKGROUND_1
    set_alpha(veil.fill, _VEIL)
    veil.line.fill.background()
    veil.shadow.inherit = False
    tree = slide.shapes._spTree
    tree.insert(place, veil._element)
    tree.insert(place, _picture(slide, path, box, fill=True)._element)


def _widen(presentation: Any) -> None:
    factor = _WIDE[0] / presentation.slide_width
    presentation.slide_width, presentation.slide_height = _WIDE
    for owner in (presentation.slide_master, *presentation.slide_layouts):
        for element in owner.element.iter(qn("a:off"), qn("a:ext")):
            for name in ("x", "cx"):
                if element.get(name) is not None:
                    element.set(name, str(int(int(element.get(name)) * factor)))


def _fill_table(slide: Any, slide_spec: dict[str, Any], box: Box) -> None:
    header, rows = cells(slide_spec)
    columns = max(len(header), *(len(row) for row in rows)) if rows else len(header)
    count = len(rows) + (1 if header else 0)
    left, top, width, height = box
    table = slide.shapes.add_table(count, columns, left, top, width, min(height, count * _ROW)).table
    offset = 0
    if header:
        for index, text in enumerate(header):
            table.cell(0, index).text = text
        offset = 1
    for row_index, row in enumerate(rows):
        for column, text in enumerate(row):
            table.cell(row_index + offset, column).text = text


def _remove(shape: Any) -> None:
    element = shape._element
    element.getparent().remove(element)


def _text_frame(slide: Any, bodies: list[Any], box: Box, used: set[int]) -> Any:
    if not bodies:
        frame = slide.shapes.add_textbox(*box).text_frame
        frame.word_wrap = True
        return frame
    body = bodies[0]
    if _box(body) != box:
        body.left, body.top, body.width, body.height = box
    used.add(body.placeholder_format.idx)
    return body.text_frame


def _build(presentation: Any, slide_spec: dict[str, Any], look: Look, ground: str) -> tuple[Any, Box | None]:
    slide = presentation.slides.add_slide(_layout(presentation, slide_spec.get("layout", "bullets")))
    worn = wear(slide, look.art) if look.art is not None else 0
    image, side = str(slide_spec.get("image") or ""), str(slide_spec.get("image_side") or "")
    if side and side not in _SIDES:
        raise ValueError(f"image_side is one of: {', '.join(_SIDES)}")
    writes = bool(slide_spec.get("items") or slide_spec.get("text"))
    used: set[int] = set()
    bodies: list[Any] = []
    table = None
    for shape in list(slide.placeholders):
        kind = shape.placeholder_format.type
        if kind in _TITLES and "title" in slide_spec:
            shape.text_frame.text = str(slide_spec["title"])
            set_title(shape, look)
            used.add(shape.placeholder_format.idx)
        elif kind == PP_PLACEHOLDER.SUBTITLE and slide_spec.get("subtitle"):
            shape.text_frame.text = str(slide_spec["subtitle"])
            write_in(shape.text_frame, look.text_color)
            used.add(shape.placeholder_format.idx)
        elif kind == PP_PLACEHOLDER.PICTURE and image and not side:
            used.add(shape.placeholder_format.idx)
            shape.insert_picture(image)
            image = ""
        elif kind == PP_PLACEHOLDER.TABLE:
            table = shape
        elif kind in _BODIES or (kind == PP_PLACEHOLDER.SUBTITLE and writes):
            bodies.append(shape)
    if image and side == "background":
        _background(slide, image, look.background or ground, _behind(presentation, look), BACK + worn)
        image, side = "", ""
    tabled = has_table(slide_spec)
    if tabled and table is not None:
        _fill_table(slide, slide_spec, _box(table))
        tabled = False
    contents = {"text": writes, "image": image, "organizer": slide_spec.get("organizer"), "table": tabled}
    wanted = [name for name, given in contents.items() if given]
    boxes = [] if look.body else [_box(body) for body in bodies]
    places = _places(wanted, boxes, side if image else "", look.body or _free_area(slide, presentation))
    if "text" in places:
        frame = _text_frame(slide, bodies, places["text"], used)
        _fill_body(frame, slide_spec)
        write_in(frame, look.text_color)
    if "image" in places:
        _picture(slide, image, places["image"], fill=bool(side))
    if "table" in places:
        _fill_table(slide, slide_spec, places["table"])
    for shape in list(slide.placeholders):
        if shape.placeholder_format.idx not in used and shape.placeholder_format.type not in _CHROME:
            _remove(shape)
    if slide_spec.get("notes"):
        slide.notes_slide.notes_text_frame.text = str(slide_spec["notes"])
    return slide, places.get("organizer")


def _on_look(organizer: Any, look: Look) -> Any:
    if look.background and isinstance(organizer, dict):
        return {"background": look.background, **organizer}
    return organizer


def _draw_organizers(
    built: list[tuple[Any, Box | None]], slides: list[Any], worn: list[Look], organizers: dict[str, Any]
) -> list[str]:
    wanted = [(index, box) for index, (_, box) in enumerate(built) if box is not None]
    if not wanted:
        return []
    asked = [(_on_look(slides[index]["organizer"], worn[index]), box) for index, box in wanted]
    warnings = []
    for (index, _), laid in zip(wanted, lay_out(organizers["command"], organizers["deck"], asked), strict=True):
        if "error" in laid:
            raise ValueError(f"slides[{index}].organizer: {laid['error']}")
        draw(built[index][0], laid)
        warnings += [f"slides[{index}]: {warning}" for warning in laid["warnings"]]
    return warnings


def replace_text(presentation: Any, replacements: dict[str, str]) -> int:
    pattern = substitution(replacements)
    if pattern is None:
        return 0
    found = 0
    for slide in presentation.slides:
        for paragraph in slide.element.iter(_PARAGRAPH):
            texts = list(paragraph.iter(_RUN_TEXT))
            joined = "".join(text.text or "" for text in texts)
            hits = len(pattern.findall(joined))
            if not hits:
                continue
            found += hits
            texts[0].text = pattern.sub(lambda match: replacements[match.group(0)], joined)
            for text in texts[1:]:
                text.text = ""
    return found


def render_pptx(spec: dict[str, Any], out: Path, organizers: dict[str, Any]) -> dict[str, Any]:
    template = spec.get("template")
    presentation = Presentation(str(template)) if template else Presentation()
    dropped = 0
    given_looks = dict(spec.get("looks") or {})
    looks = read_looks(given_looks, list(presentation.slides))
    replaced = replace_text(presentation, {str(k): str(v) for k, v in dict(spec.get("replace", {})).items()})
    if template and not spec.get("keep_slides", False):
        dropped = _drop_slides(presentation)
    if not template:
        _widen(presentation)
    slides = spec.get("slides", [])
    ground = str(organizers.get("deck", {}).get("background") or "")
    worn = [look_of(looks, slide_spec.get("layout", "bullets")) for slide_spec in slides]
    built = [_build(presentation, slide_spec, look, ground) for slide_spec, look in zip(slides, worn, strict=True)]
    warnings = _draw_organizers(built, slides, worn, organizers)
    presentation.save(str(out))
    return {
        "path": str(out),
        "format": "pptx",
        "template": str(template) if template else None,
        "template_slides_dropped": dropped,
        "replaced": replaced,
        "slides": len(built),
        "layouts_used": [slide.slide_layout.name for slide, _ in built],
        "ignored": [
            *(f"looks.{name}.{key}" for name, look in given_looks.items() for key in look if key not in LOOK_KEYS),
            *unused(slides, "slides", lambda _: _SLIDE_KEYS),
        ],
        "warnings": warnings,
    }
