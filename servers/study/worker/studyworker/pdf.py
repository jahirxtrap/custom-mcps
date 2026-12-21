"""A PDF read in-process by pdfium: the text of its pages, their sizes, and a sheet of how they look."""
from __future__ import annotations

from math import ceil
from typing import Any

from PIL import Image, ImageDraw, ImageFont
from pypdfium2 import PdfDocument

SHEET_LIMIT = 12
GAP = 16
LABEL = 30
LABEL_SIZE = 18
BACKGROUND = (226, 226, 226)
INK = (40, 40, 40)
LAYOUTS = ((1, 1100, 1), (2, 700, 2), (6, 480, 3))
DENSE = (360, 4)


def pdf_pages(path: str) -> list[str]:
    document = PdfDocument(path)
    try:
        return [page.get_textpage().get_text_bounded() for page in document]
    finally:
        document.close()


def _chosen(spec: str, count: int) -> list[int]:
    if not spec.strip():
        return list(range(1, count + 1))
    chosen: set[int] = set()
    for part in spec.split(","):
        first, _, last = part.strip().partition("-")
        try:
            start = int(first)
            end = int(last) if last else start
        except ValueError:
            raise ValueError(f"pages takes numbers and ranges such as '1-3,7', not '{part.strip()}'") from None
        if not 1 <= start <= end <= count:
            raise ValueError(f"pages '{part.strip()}' falls outside 1-{count}")
        chosen.update(range(start, end + 1))
    return sorted(chosen)


def _sheet(document: PdfDocument, pages: list[int], target: str) -> dict[str, Any]:
    shown = pages[:SHEET_LIMIT]
    width, columns = next(((width, columns) for most, width, columns in LAYOUTS if len(shown) <= most), DENSE)
    columns = min(columns, len(shown))
    thumbs = []
    for number in shown:
        page = document[number - 1]
        thumbs.append((number, page.render(scale=width / page.get_width()).to_pil().convert("RGB")))
    cell = max(image.height for _, image in thumbs) + LABEL
    rows = ceil(len(thumbs) / columns)
    canvas = Image.new("RGB", (GAP + columns * (width + GAP), GAP + rows * (cell + GAP)), BACKGROUND)
    draw = ImageDraw.Draw(canvas)
    font = ImageFont.load_default(size=LABEL_SIZE)
    for index, (number, image) in enumerate(thumbs):
        left = GAP + index % columns * (width + GAP)
        top = GAP + index // columns * (cell + GAP)
        canvas.paste(image, (left, top))
        draw.text((left, top + image.height + 6), str(number), fill=INK, font=font)
    canvas.save(target)
    return {"rendered": shown, "size": list(canvas.size)}


def pdf_inspect(path: str, pages: str, text: bool, target: str | None) -> dict[str, Any]:
    document = PdfDocument(path)
    try:
        count = len(document)
        chosen = _chosen(pages, count)
        sizes, blank = [], []
        for index in range(count):
            page = document[index]
            sizes.append(list(page.get_size()))
            if next(page.get_objects(), None) is None:
                blank.append(index + 1)
        answer: dict[str, Any] = {
            "pages": count,
            "chosen": chosen,
            "sizes": sizes,
            "blank": blank,
            "metadata": document.get_metadata_dict(skip_empty=True),
        }
        if text:
            answer["text"] = {str(number): document[number - 1].get_textpage().get_text_bounded() for number in chosen}
        if target and chosen:
            answer["sheet"] = _sheet(document, chosen, target)
        return answer
    finally:
        document.close()
