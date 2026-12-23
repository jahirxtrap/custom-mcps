from __future__ import annotations

import pytest
from docx import Document
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Cm
from PIL import Image
from pptx import Presentation
from reportlab.pdfgen import canvas
from studyworker.office import inspect_template
from studyworker.pdf import pdf_pages
from studyworker.render import render_document


@pytest.fixture
def picture(tmp_path):
    path = tmp_path / "figure.png"
    Image.new("RGB", (320, 180), (30, 80, 150)).save(path)
    return path


@pytest.fixture
def word_template(tmp_path):
    document = Document()
    document.sections[0].header.paragraphs[0].text = "UNIVERSITY OF EXAMPLE"
    split = document.add_paragraph()
    split.add_run("STUDENT ")
    split.add_run("NAME")
    document.add_paragraph("COURSE")
    document.add_paragraph("Sample paragraph to drop.")
    run = document.add_paragraph("Cover: ").add_run()
    picture = OxmlElement("w:pict")
    box = OxmlElement("w:txbxContent")
    paragraph = OxmlElement("w:p")
    inner_run = OxmlElement("w:r")
    text = OxmlElement("w:t")
    text.text = "PROGRAM"
    inner_run.append(text)
    paragraph.append(inner_run)
    box.append(paragraph)
    picture.append(box)
    run._r.append(picture)
    path = tmp_path / "format.docx"
    document.save(path)
    return path


def test_docx_on_a_template_replaces_cover_texts_and_appends_content(tmp_path, word_template, picture):
    spec = {
        "format": "docx",
        "template": str(word_template),
        "replace": {
            "STUDENT NAME": "Jane Doe",
            "COURSE": "Course X",
            "PROGRAM": "Program Y",
            "UNIVERSITY OF EXAMPLE": "UNIVERSITY X",
        },
        "remove": ["Sample paragraph to drop."],
        "toc": True,
        "font": {"name": "Times New Roman", "size": 12, "line_spacing": 2},
        "blocks": [
            {"type": "heading", "text": "Introduction", "level": 1},
            {"type": "text", "text": "First paragraph."},
            {"type": "quote", "text": "A quote."},
            {"type": "list", "items": ["one", "two"]},
            {"type": "list", "items": ["a", "b"], "ordered": True},
            {"type": "table", "header": ["A", "B"], "rows": [["1", "2"]], "caption": "Table 1. Test"},
            {"type": "image", "path": str(picture), "width_cm": 8, "caption": "Figure 1"},
            {"type": "pagebreak"},
            {"type": "references", "items": ["Author, A. (2020). Title. Publisher."]},
        ],
    }
    out = tmp_path / "work.docx"
    result = render_document(spec, out)
    assert (result["format"], result["replaced"], result["removed"], result["blocks"]) == ("docx", 4, 1, 9)

    report = inspect_template(str(out))
    texts = [item["text"] for item in report["body"]]
    assert texts[:4] == ["Jane Doe", "Course X", "Cover:", "Program Y"]
    assert report["text_boxes"] == ["Program Y"]
    assert report["headers_footers"] == {"header": ["UNIVERSITY X"]}
    assert "Sample paragraph to drop." not in texts
    assert "Introduction" in texts and "First paragraph." in texts and "A quote." in texts
    assert (report["tables"], report["images"]) == (1, 1)
    paragraph_styles = ["Caption", "Heading 1", "List Bullet", "List Number", "Normal", "Quote"]
    assert report["styles"]["used"] == {"paragraph": paragraph_styles, "table": ["Table Grid"]}
    assert report["body"][0]["style"] == "Normal"
    assert report["styles"]["for_blocks"]["Heading 1"] is True and report["styles"]["for_blocks"]["Table Grid"] is True
    assert report["body"][4]["style"] == "Heading 1"

    document = Document(str(out))
    assert document.styles["Normal"].font.name == "Times New Roman"
    references = [p for p in document.paragraphs if p.text.startswith("Author, A.")]
    assert references[0].paragraph_format.first_line_indent < 0
    assert document.settings.element.find(qn("w:updateFields")) is not None


def test_docx_without_template_writes_a_title_block(tmp_path):
    out = tmp_path / "plain.docx"
    spec = {"format": "docx", "title": "My essay", "author": "Jane", "blocks": [{"type": "text", "text": "Body."}]}
    render_document(spec, out)
    texts = [item["text"] for item in inspect_template(str(out))["body"]]
    assert texts == ["My essay", "Jane", "Body."]


def test_template_inspect_clips_long_texts_and_keeps_every_paragraph(tmp_path):
    document = Document()
    document.add_paragraph("word " * 100)
    for index in range(70):
        document.add_paragraph(f"Paragraph {index}")
    path = tmp_path / "long.docx"
    document.save(path)

    report = inspect_template(str(path))
    assert (len(report["body"]), report["body_paragraphs"]) == (71, 71)
    assert len(report["body"][0]["text"]) == 160 and report["body"][0]["cut"] is True
    assert "cut" not in report["body"][1]

    clipped = report["body"][0]["text"]
    spec = {"format": "docx", "template": str(path), "remove": [clipped, "Paragraph 3", "Para"]}
    result = render_document(spec, tmp_path / "out.docx")
    assert result["removed"] == 2
    texts = [item["text"] for item in inspect_template(str(tmp_path / "out.docx"))["body"]]
    assert texts[:3] == ["Paragraph 0", "Paragraph 1", "Paragraph 2"] and "Paragraph 3" not in texts


def test_docx_rejects_unknown_blocks(tmp_path):
    with pytest.raises(ValueError):
        render_document({"format": "docx", "blocks": [{"type": "video"}]}, tmp_path / "bad.docx")


def test_pptx_fills_layouts_by_alias_and_drops_empty_placeholders(tmp_path, picture):
    spec = {
        "format": "pptx",
        "slides": [
            {"layout": "cover", "title": "Title", "subtitle": "Sub"},
            {
                "layout": "bullets",
                "title": "Points",
                "items": ["one", {"lead": "Two.", "text": "detail", "level": 1}],
                "notes": "say this",
            },
            {"layout": "image", "title": "Figure", "image": str(picture)},
            {"layout": "table", "title": "Table", "table": {"header": ["A", "B"], "rows": [["1", "2"]]}},
            {"layout": "two", "title": "Both", "items": ["x"], "image": str(picture)},
        ],
    }
    out = tmp_path / "deck.pptx"
    result = render_document(spec, out)
    assert result["slides"] == 5 and result["layouts_used"][0] == "Title Slide"

    report = inspect_template(str(out))
    assert report["slide_cm"] == [33.87, 19.05]
    assert [slide["title"] for slide in report["slides"]] == ["Title", "Points", "Figure", "Table", "Both"]
    assert report["slides"][1]["texts"] == ["Points", "one\nTwo. detail"]
    presentation = Presentation(str(out))
    assert presentation.slides[1].notes_slide.notes_text_frame.text == "say this"
    frames = [shape.text_frame.text for slide in presentation.slides for shape in slide.shapes if shape.has_text_frame]
    assert not any("Click to add" in text for text in frames)
    assert any(getattr(shape, "image", None) is not None for shape in presentation.slides[2].shapes)
    assert any(shape.has_table for shape in presentation.slides[3].shapes)
    assert any(getattr(shape, "image", None) is not None for shape in presentation.slides[4].shapes)


def test_pptx_contents_share_a_slide_without_overlapping(tmp_path, picture):
    table = {"header": ["A", "B"], "rows": [["1", "2"]]}
    spec = {"format": "pptx", "slides": [
        {"title": "Whole", "image": str(picture)},
        {"title": "Beside", "items": ["one"], "image": str(picture)},
        {"title": "Left", "items": ["one"], "image": str(picture), "image_side": "left"},
        {"title": "Three", "text": "words", "image": str(picture), "table": table}]}
    render_document(spec, tmp_path / "deck.pptx")
    deck = Presentation(str(tmp_path / "deck.pptx"))
    title = deck.slides[0].shapes.title
    assert abs(title.left + title.width / 2 - deck.slide_width / 2) < deck.slide_width / 100
    for slide in deck.slides:
        spans = sorted((shape.left, shape.left + shape.width) for shape in slide.shapes if shape != slide.shapes.title)
        assert all(one[1] <= other[0] for one, other in zip(spans, spans[1:], strict=False))
        assert spans[0][0] >= 0 and spans[-1][1] <= deck.slide_width
    whole = next(shape for shape in deck.slides[0].shapes if getattr(shape, "image", None))
    assert abs(whole.width / whole.height - 320 / 180) < 0.01
    with pytest.raises(ValueError, match="background"):
        wrong = {"title": "x", "image": str(picture), "image_side": "top"}
        render_document({"format": "pptx", "slides": [wrong]}, tmp_path / "bad.pptx")


def test_pptx_wears_the_design_drawn_on_the_sample_slides(tmp_path, picture):
    template = tmp_path / "drawn.pptx"
    base = Presentation()
    for text in ("COVER ART", "CONTENT ART"):
        sample = base.slides.add_slide(base.slide_layouts[6])
        sample.shapes.add_picture(str(picture), 0, 0, base.slide_width, base.slide_height)
        sample.shapes.add_textbox(0, 0, Cm(5), Cm(1)).text_frame.text = text
    base.save(str(template))
    assert [slide.get("full_picture") for slide in inspect_template(str(template))["slides"]] == [True, True]

    looks = {"cover": {"sample": 1}, "default": {
        "sample": 2, "title_cm": [1, 0, 20, 3], "title_color": "#ffffff", "title_size": 30, "body_cm": [1, 4, 22, 13],
        "text_color": "102030", "shadow": True}}
    spec = {"format": "pptx", "template": str(template), "looks": looks, "replace": {"CONTENT ART": "MY COURSE"},
            "slides": [{"layout": "cover"}, {"title": "One", "items": ["point"]},
                       {"title": "Two", "items": ["point"], "image": str(picture), "image_side": "background"}]}
    result = render_document(spec, tmp_path / "worn.pptx")
    assert result["ignored"] == ["looks.default.shadow"]
    assert (result["replaced"], result["template_slides_dropped"]) == (1, 2)
    cover, one, two = Presentation(str(tmp_path / "worn.pptx")).slides
    assert cover.shapes[0].image.blob == picture.read_bytes() and cover.shapes[1].text_frame.text == "COVER ART"
    assert one.shapes[1].text_frame.text == "MY COURSE"
    title, body = one.shapes.title, next(shape for shape in one.placeholders if shape.placeholder_format.idx == 1)
    assert (title.top, title.height, body.top, body.height) == (0, Cm(3), Cm(4), Cm(13))
    run = title.text_frame.paragraphs[0].runs[0]
    assert (str(run.font.color.rgb), run.font.size.pt) == ("FFFFFF", 30)
    assert str(body.text_frame.paragraphs[0].runs[0].font.color.rgb) == "102030"
    behind = two.shapes[2]
    assert (behind.top, behind.top + behind.height, behind.width) == (Cm(3), Cm(17), 9144000)
    for slide in (cover, one, two):
        ids = [shape.shape_id for shape in slide.shapes]
        assert len(ids) == len(set(ids))
    with pytest.raises(ValueError, match="from 1 to 2"):
        render_document({**spec, "looks": {"default": {"sample": 9}}}, tmp_path / "bad.pptx")


def test_pptx_on_a_template_keeps_or_drops_its_slides(tmp_path):
    base = tmp_path / "format.pptx"
    sample = {"format": "pptx", "slides": [{"layout": "cover", "title": "INSTITUTION", "subtitle": "Sample"}]}
    render_document(sample, base)

    kept = render_document(
        {"format": "pptx", "template": str(base), "keep_slides": True, "replace": {"INSTITUTION": "My School"},
         "slides": [{"layout": "Title Only", "title": "Extra"}]},
        tmp_path / "kept.pptx",
    )
    assert (kept["template_slides_dropped"], kept["replaced"], kept["slides"]) == (0, 1, 1)
    report = inspect_template(str(tmp_path / "kept.pptx"))
    assert [slide["title"] for slide in report["slides"]] == ["My School", "Extra"]

    only = {"format": "pptx", "template": str(base), "slides": [{"layout": 1, "title": "Only"}]}
    dropped = render_document(only, tmp_path / "dropped.pptx")
    assert dropped["template_slides_dropped"] == 1
    assert [slide["title"] for slide in inspect_template(str(tmp_path / "dropped.pptx"))["slides"]] == ["Only"]


def test_pptx_names_the_available_layouts_on_a_miss(tmp_path):
    with pytest.raises(ValueError, match="Title Slide"):
        render_document({"format": "pptx", "slides": [{"layout": "nonexistent", "title": "x"}]}, tmp_path / "bad.pptx")


def test_pptx_aliases_follow_the_layout_type_in_any_language(tmp_path):
    template = tmp_path / "renamed.pptx"
    deck = Presentation()
    for index, layout in enumerate(deck.slide_layouts):
        layout.name = f"Disposition {index}"
    deck.save(str(template))
    slides = [{"layout": alias, "title": alias} for alias in ("cover", "bullets", "section", "two", "blank")]
    result = render_document({"format": "pptx", "template": str(template), "slides": slides}, tmp_path / "d.pptx")
    assert result["layouts_used"] == ["Disposition 0", "Disposition 1", "Disposition 2", "Disposition 3",
                                      "Disposition 6"]


def test_tables_take_either_form_and_unused_keys_are_named(tmp_path, picture):
    table = {"type": "table", "table": {"header": ["a", "b"], "rows": [["1", "2"]], "headers": ["x"]}}
    loose = {"type": "table", "header": ["a"], "rows": [["1"]], "colour": "red"}
    image = {"type": "image", "path": str(picture), "width_cm": 6, "caption": "Figure"}
    report = render_document({"format": "report", "toc": False, "blocks": [table, loose, image]}, tmp_path / "r.pdf")
    assert report["ignored"] == ["blocks[0].table.headers", "blocks[1].colour"]
    word = render_document({"format": "docx", "blocks": [table, loose]}, tmp_path / "w.docx")
    assert word["ignored"] == ["blocks[0].table.headers", "blocks[1].colour"]
    assert [len(table.rows) for table in Document(str(tmp_path / "w.docx")).tables] == [2, 2]
    deck = render_document({"format": "pptx", "slides": [{"layout": "table", "title": "T", "header": ["a"],
                                                          "rows": [["1"]], "speed": 2}]}, tmp_path / "p.pptx")
    assert deck["ignored"] == ["slides[0].speed"]
    shapes = Presentation(str(tmp_path / "p.pptx")).slides[0].shapes
    assert any(shape.has_table for shape in shapes)


def test_template_inspect_rejects_other_files(tmp_path):
    other = tmp_path / "notes.txt"
    other.write_text("x", encoding="utf-8")
    with pytest.raises(ValueError):
        inspect_template(str(other))


def test_pdf_pages_come_out_in_order(tmp_path):
    path = tmp_path / "two.pdf"
    document = canvas.Canvas(str(path))
    for text in ("first page", "second page"):
        document.drawString(72, 760, text)
        document.showPage()
    document.save()
    assert [page.strip() for page in pdf_pages(str(path))] == ["first page", "second page"]
