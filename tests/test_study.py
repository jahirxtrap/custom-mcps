from __future__ import annotations

import base64
import json
import os
import subprocess
import sys
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

import pytest
from reportlab.pdfgen import canvas

TOOLS = [
    "area_add", "burstiness", "check_links", "cite", "concept_map", "final_check", "grammar_check", "image_search",
    "pdf_inspect", "reference_add", "render_document", "study_guide", "template_inspect", "to_pdf", "toolkit",
    "workspace_init", "workspace_status", "writing_check",
]
JAR = "languagetool-commandline.jar"


@pytest.fixture(scope="module")
def study(rust_server):
    return rust_server("study")


def _pdf(path: Path, pages: list[list[str]]) -> Path:
    document = canvas.Canvas(str(path))
    for lines in pages:
        for row, line in enumerate(lines):
            document.drawString(72, 760 - 16 * row, line)
        document.showPage()
    document.save()
    return path


def _command(folder: Path, name: str, script: str) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    source = folder / f"{name}_fake.py"
    source.write_text(script, encoding="utf-8")
    if os.name == "nt":
        (folder / f"{name}.cmd").write_text(f'@"{sys.executable}" "{source}" %*\r\n', encoding="utf-8")
        return
    launcher = folder / name
    launcher.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{source}" "$@"\n', encoding="utf-8")
    launcher.chmod(0o755)


def _serve(handler: type[BaseHTTPRequestHandler]) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    Thread(target=server.serve_forever, daemon=True).start()
    return server


def _url(server: ThreadingHTTPServer) -> str:
    return f"http://127.0.0.1:{server.server_port}/"


def test_study_registers_its_tools(study):
    assert study.tools() == TOOLS


def test_writing_check_detects_spanish_with_accents(study):
    report = study.call("writing_check", text="Es importante señalar que conviene profundizar en el tema actual.")
    assert report["categories"]["filler"]["count"] >= 2 and report["score"] < 100


def test_writing_check_detects_english_and_em_dash(study):
    report = study.call("writing_check", text="It's important to note that we delve into the topic \u2014 really.")
    assert {"filler", "em_dash"} <= set(report["categories"]) and report["total_hits"] >= 2
    meta = study.call("writing_check", text="As an AI language model, it is not just fast but reliable.")
    assert {"meta_commentary", "negative_parallelism"} <= set(meta["categories"])


def test_writing_check_sees_repeated_openings_in_any_language(study):
    report = study.call(
        "writing_check",
        text="La estadística descriptiva organiza los datos.\nLa estadística descriptiva resume la información. "
        "La estadística descriptiva presenta los resultados. Luego viene otra cosa. Luego sigue.",
    )
    hits = report["categories"]["repeated_openings"]
    assert hits["count"] == 1 and hits["hits"][0] == {"match": "La estadística x3", "line": 1}
    assert "repeated_openings" not in study.call("writing_check", text="The study grew. The study ended.")["categories"]


def test_writing_check_knows_the_cabe_family_and_history_openers(study):
    report = study.call(
        "writing_check",
        text="Cabe mencionar que el tema importa. Cabe señalar que hay matices. Cabe recalcar que la fuente es "
        "oficial. A lo largo de la historia el deporte cambió. It is worth mentioning this throughout history.",
    )
    assert report["categories"]["filler"]["count"] == 6


def test_clean_text_scores_high_and_burstiness_rewards_variation(study):
    calm = "The river rose at dawn. Birds left the reeds. We waited by the old bridge."
    report = study.call("writing_check", text=calm)
    assert (report["score"], report["categories"]) == (100, {})
    uniform = study.call("burstiness", text="Cats run fast here. Dogs jump high now. Birds fly far away.")
    varied = study.call(
        "burstiness", text="It rained. The long, winding road climbed past the silent hills toward dusk. Stop."
    )
    assert uniform["score"] <= varied["score"] and "label" in uniform


def test_cite_builds_apa_in_text_and_bibtex(study):
    fields = {"type": "article", "authors": ["Smith, John", "Lee, Ana"], "year": 2020, "title": "On something",
              "journal": "Journal of Things", "volume": 3, "issue": 2, "pages": "10-20", "doi": "10.1/x"}
    report = study.call("cite", fields=json.dumps(fields))
    assert "Smith, J." in report["apa"] and "https://doi.org/10.1/x" in report["apa"]
    assert report["in_text"] == "(Smith & Lee, 2020)" and report["bibtex"].startswith("@article{smith2020,")
    assert report["ignored"] == []
    assert study.call("cite") == {"error": "provide 'fields' (JSON) or 'doi'"}


def test_cite_writes_institutions_whole_and_names_unused_fields(study):
    fields = {"type": "book", "authors": [{"name": "Ministry of Education", "group": True}], "year": 2016,
              "title": "Curriculum", "publisher": "MoE", "journal": "Not a book field"}
    report = study.call("cite", fields=json.dumps(fields))
    assert report["apa"] == "Ministry of Education. (2016). *Curriculum*. MoE."
    assert report["in_text"] == "(Ministry of Education, 2016)" and report["ignored"] == ["journal"]
    assert "author = {{Ministry of Education}}" in report["bibtex"] and report["warnings"] == []
    assert "unknown type 'poem'" in study.call("cite", fields=json.dumps({"type": "poem", "title": "T"}))


def test_cite_speaks_the_locale_and_warns_about_names_without_a_comma(study):
    fields = {"type": "report", "authors": ["Ministry of Education of Freedonia"], "title": "Survey",
              "number": 7, "month": "Juli"}
    english = study.call("cite", fields=json.dumps(fields))
    assert english["apa"].startswith("Freedonia, M. O. E. O. (n.d.). *Survey* (Report No. 7).")
    assert english["ignored"] == ["month"] and english["warnings"][0].startswith("'Ministry of Education")
    german = study.call("cite", fields=json.dumps(fields), language="de")
    assert "(o.\u00a0J.). *Survey* (Bericht Nr. 7)." in german["apa"] and german["ignored"] == []
    assert "unknown language 'xx'" in study.result("cite", fields=json.dumps(fields), language="xx").content[0].text


def _map(study, tmp_path: Path, spec: dict) -> tuple[bytes, str]:
    result = study.result("concept_map", spec=json.dumps(spec), out_dir=str(tmp_path))
    image, line = result.content
    assert (image.type, image.mime_type) == ("image", "image/png")
    return base64.b64decode(image.data), line.text


def test_concept_map_returns_the_image_and_its_path(study, tmp_path):
    spec = {"central": "Photosynthesis", "branches": [
        {"label": "Inputs", "items": ["Light", "Water", {"label": "Gas", "text": "CO2"}]},
        {"label": "Outputs", "items": ["Glucose", "Oxygen"]}]}
    data, line = _map(study, tmp_path, spec)
    path, mime, size = line.split(" ")
    width, height = (int(value) for value in size.removeprefix("size=").split("x"))
    assert data.startswith(b"\x89PNG") and mime == "mime=image/png" and width > 100 and height > 100
    assert Path(path.removeprefix("path=")).read_bytes() == data and Path(path.removeprefix("path=")).parent == tmp_path


def test_concept_map_font_draws_accents(study, tmp_path):
    images = [_map(study, tmp_path, {"central": text})[0] for text in ("á", "à", "ñ", "n")]
    assert images[0] != images[1] and images[2] != images[3]


def test_pdf_inspect_reports_pages_fonts_and_a_sheet_of_the_chosen_pages(study, tmp_path):
    source = _pdf(tmp_path / "work.pdf", [["First page"], [], ["Third page"]])
    result = study.result("pdf_inspect", path=str(source), pages="1,3", text=True, out_dir=str(tmp_path))
    image, line, text = result.content
    report = json.loads(text.text)
    assert (image.type, image.mime_type) == ("image", "image/png") and line.text.endswith("pages=1, 3")
    assert Path(report["sheet"]).read_bytes() == base64.b64decode(image.data)
    assert (report["pages"], report["blank_pages"], report["rendered_pages"]) == (3, "2", "1, 3")
    assert report["page_sizes"] == [{"size": "210 x 297 mm", "paper": "A4", "orientation": "portrait", "pages": "1-3"}]
    assert [(font["name"], font["embedded"]) for font in report["fonts"]] == [("Helvetica", False)]
    assert report["fonts_not_embedded"] == 1
    assert {page: words.strip() for page, words in report["text"].items()} == {"1": "First page", "3": "Third page"}
    quiet = study.call("pdf_inspect", path=str(source), render=False)
    assert "sheet" not in quiet and "text" not in quiet and quiet["pages"] == 3
    assert "falls outside 1-3" in study.result("pdf_inspect", path=str(source), pages="2-5").content[0].text
    assert "is not a PDF" in study.call("pdf_inspect", path=__file__)["error"]


def test_study_guide_topics_aliases_and_toolkit(study):
    assert "em dash" in study.call("study_guide", topic="writing").lower()
    images = study.call("study_guide", topic="images").lower()
    assert "wikimedia" in images and "pollinations" in images
    assert study.call("study_guide", topic="photos") == study.call("study_guide", topic="images")
    slides = study.call("study_guide", topic="slides").lower()
    assert "touying" in slides and "--root" in slides and "marp" not in slides
    documents = study.call("study_guide", topic="documents").lower()
    assert "pandoc" in documents and "reportlab" in documents and "bibtex" in documents
    assert study.call("study_guide", topic="word") == study.call("study_guide", topic="documents")
    assert "openalex" in study.call("toolkit", topic="research").lower()
    assert "Unknown" in study.call("toolkit", topic="nope") and "chrom" not in study.call("toolkit").lower()
    grammar = study.call("toolkit", topic="grammar")
    assert "LanguageTool" in grammar and "LANGUAGETOOL_URL" in grammar and "LANGUAGETOOL_HOME" in grammar


def test_toolkit_description_names_every_group(study):
    async def describe(client):
        return next(tool.description for tool in await client.list_tools() if tool.name == "toolkit")

    description = study._session(describe)
    assert "(documents, slides, research, citations, diagrams, typst, images, video, humanize, grammar)" in description


def test_toolkit_prints_from_the_command_line(rust_binary):
    command = [str(rust_binary("study")), "toolkit", "typst"]
    done = subprocess.run(command, capture_output=True, text=True, encoding="utf-8")
    assert done.returncode == 0 and done.stdout.startswith("# Study toolkit (ecosystem)") and "## typst" in done.stdout


def test_image_search_brief_sends_to_free_sources_first(study):
    brief = study.call("image_search", subject="Great Wall of China", kind="photo")
    names = {provider["name"] for provider in brief["providers"]}
    assert {"Wikimedia Commons", "Openverse"} <= names and brief["queries"][0] == "Great Wall of China"
    assert "explicitly" in brief["ai_generation"]["when"] and "AI" in brief["decision"]


def test_render_document_builds_report_and_slides_through_the_python_part(study, tmp_path):
    report = {"format": "report", "title": "Water quality", "abstract": "Short abstract.", "watermark": "DRAFT",
              "blocks": [{"type": "heading", "text": "Findings"}, {"type": "text", "text": "Body paragraph."},
                         {"type": "table", "header": ["Source", "Value"], "rows": [["A", "1.0"]], "highlight": 0},
                         {"type": "chart", "kind": "bar", "categories": ["A", "B"], "values": [95, 38]},
                         {"type": "columns", "count": 2}, {"type": "text", "text": "Two column text."},
                         {"type": "columns", "count": 1},
                         {"type": "references", "items": ["Author, A. (2020). A title."]}]}
    info = study.call("render_document", spec=json.dumps(report), out_dir=str(tmp_path))
    assert info["format"] == "report" and info["pages"] >= 2 and Path(info["path"]).read_bytes().startswith(b"%PDF")
    assert Path(info["path"]).parent == tmp_path and Path(info["path"]).name.startswith("report_")
    slides = {"format": "slides", "title": "Deck", "out": str(tmp_path / "deck.pdf"), "slides": [
        {"layout": "cover", "title": "Deck", "subtitle": "Subtitle"},
        {"layout": "bullets", "title": "Points", "reveal": True,
         "items": [{"lead": "One.", "text": "first"}, {"lead": "Two.", "text": "second"}]},
        {"layout": "closing", "title": "End", "lines": ["Thanks"]}]}
    info = study.call("render_document", spec=json.dumps(slides))
    assert (info["format"], info["pages"], info["path"]) == ("slides", 4, str(tmp_path / "deck.pdf"))


def test_render_document_names_files_after_their_format(study, tmp_path):
    for fmt, body in (("docx", {"blocks": [{"type": "text", "text": "Hi"}]}), ("pptx", {"slides": [{"title": "Hi"}]})):
        info = study.call("render_document", spec=json.dumps({"format": fmt, **body}), out_dir=str(tmp_path))
        assert Path(info["path"]).suffix == f".{fmt}" and Path(info["path"]).is_file()
    wrong = study.result("render_document", spec=json.dumps({"format": "docx", "out": str(tmp_path / "x.pdf")}))
    assert wrong.is_error and "must end in .docx" in wrong.content[0].text


def test_a_relative_out_lands_in_out_dir_with_an_absolute_path(study, tmp_path):
    result = study.result("concept_map", spec=json.dumps({"central": "X", "out": "map.png"}), out_dir=str(tmp_path))
    line = result.content[-1].text
    assert line.startswith(f"path={tmp_path / 'map.png'} ") and (tmp_path / "map.png").is_file()


def test_render_document_reports_what_the_python_part_refuses(study, tmp_path):
    poster = study.result("render_document", spec=json.dumps({"format": "poster", "out": str(tmp_path / "x.pdf")}))
    assert poster.is_error and "unknown format 'poster'" in poster.content[0].text
    assert study.result("render_document", spec="not json").is_error


def test_render_document_says_where_the_python_part_should_be(study, tmp_path):
    lost = study.with_env(PLUGIN_ROOT="").result("render_document", spec=json.dumps({"out": str(tmp_path / "x.pdf")}))
    assert lost.is_error and "PLUGIN_ROOT" in lost.content[0].text


def test_workspace_lifecycle(study, tmp_path):
    info = study.call("workspace_init", path=str(tmp_path), areas="Cell Biology, , ")
    assert "CLAUDE.md" in info["created"] and info["areas"] == ["cell-biology"]
    assert (tmp_path / "areas" / "cell-biology" / "knowledge.md").exists()
    assert (tmp_path / "areas" / "cell-biology" / "out").is_dir()
    template = (tmp_path / "templates" / "paper-apa7.typ").read_text(encoding="utf-8")
    assert "@preview/versatile-apa:" in template and "#bibliography(" in template
    claude = (tmp_path / "CLAUDE.md").read_text(encoding="utf-8")
    assert "grammar_check" in claude and "once over the complete text" in claude

    assert study.call("area_add", path=str(tmp_path), name="World History")["area"] == "world-history"
    book = {"type": "book", "authors": ["Bloch, Marc"], "year": 1949, "title": "The Historian's Craft"}
    first = study.call("reference_add", path=str(tmp_path), area="World History", fields=json.dumps(book))
    other = json.dumps({**book, "title": "Other"})
    again = study.call("reference_add", path=str(tmp_path), area="World History", fields=other)
    assert (first["key"], again["key"]) == ("bloch1949", "bloch1949a")

    status = study.call("workspace_status", path=str(tmp_path))
    history = next(area for area in status["areas"] if area["area"] == "world-history")
    assert status["area_count"] == 2 and history["references"] == 2 and history["bib_issues"] == []
    bib = tmp_path / "areas" / "world-history" / "references.bib"
    with bib.open("a", encoding="utf-8") as handle:
        handle.write("\n@misc{bloch1949,\n  year = {n.d.}\n}\n")
    areas = study.call("workspace_status", path=str(tmp_path))["areas"]
    history = next(area for area in areas if area["area"] == "world-history")
    assert history["bib_issues"] == [
        "bloch1949: the key is used by more than one entry", "bloch1949: year 'n.d.' is not a four-digit year",
    ]
    missing = study.result("area_add", path=str(tmp_path / "nowhere"), name="X")
    assert missing.is_error and "run workspace_init first" in missing.content[0].text


def test_workspace_template_shares_one_environment_and_an_out_dir_helper(study, tmp_path):
    study.call("workspace_init", path=str(tmp_path), areas="History")
    requirements = (tmp_path / "requirements.txt").read_text(encoding="utf-8").split()
    assert {"python-docx", "python-pptx", "pillow"} <= set(requirements)
    work = tmp_path / "areas" / "history" / "documents" / "essay"
    work.mkdir(parents=True)
    script = work / "build.py"
    script.write_text(
        "import sys\nfrom pathlib import Path\nsys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools'))\n"
        "from paths import out_dir\nprint(out_dir(__file__))\n",
        encoding="utf-8",
    )
    done = subprocess.run([sys.executable, str(script)], capture_output=True, text=True, check=True)
    assert Path(done.stdout.strip()) == (tmp_path / "areas" / "history" / "out").resolve()
    stray = tmp_path / "stray.py"
    stray.write_text(script.read_text(encoding="utf-8").replace("parents[4]", "parents[0]"), encoding="utf-8")
    failed = subprocess.run([sys.executable, str(stray)], capture_output=True, text=True)
    assert failed.returncode != 0 and "is not inside areas/<area>/" in failed.stderr


def test_workspace_status_lists_what_the_workspace_really_holds(study, tmp_path):
    study.call("workspace_init", path=str(tmp_path), areas="Physics")
    (tmp_path / "tools" / "cover.py").write_text('"""Cover page with the institution banner."""\n', encoding="utf-8")
    (tmp_path / "tools" / "crop.py").write_text('"""\n    Crops images\n    to a square.\n    """\n', encoding="utf-8")
    (tmp_path / "tools" / "broken.py").write_text('"""Broken."""\ndef (:\n', encoding="utf-8")
    (tmp_path / "templates" / "format.docx").write_bytes(b"x")
    (tmp_path / "memory" / "works" / "2026-11-15-essay.md").write_text(
        "---\ndate: 2026-11-15\narea: physics\nstatus: delivered\nfiles:\n  - areas/physics/out/essay.docx\n"
        "---\nbrief\n",
        encoding="utf-8",
    )
    area = tmp_path / "areas" / "physics"
    (area / "documents" / "essay").mkdir(parents=True)
    (area / "documents" / "essay" / "build.py").write_text("", encoding="utf-8")
    (area / "slides" / "talk").mkdir(parents=True)
    (area / "out" / "essay.docx").write_bytes(b"")
    (area / "out" / "talk.pptx").write_bytes(b"")

    status = study.call("workspace_status", path=str(tmp_path))
    paths_line = (tmp_path / "tools" / "paths.py").read_text(encoding="utf-8").splitlines()[0].strip('"')
    assert status["tools"] == [
        {"module": "broken", "does": ""}, {"module": "cover", "does": "Cover page with the institution banner."},
        {"module": "crop", "does": "Crops images"}, {"module": "paths", "does": paths_line},
    ]
    templates = {"docx": ["format.docx"], "json": ["concept-map-example.json"], "typ": ["paper-apa7.typ"]}
    assert status["templates"] == templates
    assert status["works"] == {"count": 1, "by_status": {"delivered": 1}, "status_issues": []}
    (tmp_path / "memory" / "works" / "2026-11-16-report.md").write_text("---\nstatus: sent\n---\n", encoding="utf-8")
    issues = study.call("workspace_status", path=str(tmp_path))["works"]["status_issues"]
    assert issues == ["2026-11-16-report.md: status 'sent' is not one of open, delivered, revised"]
    physics = status["areas"][0]
    assert physics["works"] == {"documents": ["essay"], "slides": ["talk"]}
    assert (physics["scripts"], physics["deliverables"]) == (1, {"docx": 1, "pptx": 1})


def test_reference_add_copies_and_converts_a_text_source(study, tmp_path):
    study.call("workspace_init", path=str(tmp_path), areas="Physics")
    source = tmp_path / "paper.txt"
    source.write_text("reference content", encoding="utf-8")
    fields = {"type": "article", "authors": ["Bohr, Niels"], "year": 1913, "title": "On atoms"}
    result = study.call(
        "reference_add", path=str(tmp_path), area="Physics", fields=json.dumps(fields), file=str(source)
    )
    assert (tmp_path / "areas" / "physics" / "library" / "sources" / "paper.txt").exists()
    assert Path(result["markdown"]).read_text(encoding="utf-8") == "reference content"


def _add_pdf(study, tmp_path: Path, pages: list[list[str]]) -> dict:
    study.call("workspace_init", path=str(tmp_path / "ws"), areas="History")
    fields = {"type": "book", "authors": ["Carr, E. H."], "year": 1961, "title": "What is history"}
    source = _pdf(tmp_path / "paper.pdf", pages)
    return study.call(
        "reference_add", path=str(tmp_path / "ws"), area="History", fields=json.dumps(fields), file=str(source)
    )


def test_reference_add_reads_a_pdf_in_order_and_cleans_it(study, tmp_path):
    pages = [["Header", "A line that goes", "on and on.", "1"], ["Header", "More text.", "2"], ["Header", "End.", "3"]]
    result = _add_pdf(study, tmp_path, pages)
    assert Path(result["markdown"]).read_text(encoding="utf-8") == "A line that goes on and on.\n\nMore text.\n\nEnd.\n"


def test_reference_add_keeps_non_ascii_letters_from_a_pdf(study, tmp_path):
    letters = "à é î õ ü ç ø å ß Ä Ö Ñ"
    assert Path(_add_pdf(study, tmp_path, [[letters]])["markdown"]).read_text(encoding="utf-8").strip() == letters


def test_reference_add_skips_an_unreadable_pdf(study, tmp_path):
    study.call("workspace_init", path=str(tmp_path / "ws"), areas="History")
    broken = tmp_path / "broken.pdf"
    broken.write_bytes(b"%PDF-1.4 not really")
    fields = json.dumps({"type": "book", "title": "T"})
    result = study.call("reference_add", path=str(tmp_path / "ws"), area="History", fields=fields, file=str(broken))
    assert result["source_copied"] and result["markdown"] is None


class LanguageTool(BaseHTTPRequestHandler):
    def do_POST(self):
        form = urllib.parse.parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode("utf-8"))
        text = form["text"][0]
        matches = [{"offset": text.index("teh"), "length": 3, "message": "typo", "replacements": [{"value": "the"}],
                    "rule": {"id": "TYPO", "category": {"id": "TYPOS"}}}] if "teh" in text else []
        language = {"code": form["language"][0]}
        data = json.dumps({"software": {"version": "6.6"}, "language": language, "matches": matches})
        self.send_response(200)
        self.end_headers()
        self.wfile.write(data.encode("utf-8"))

    def log_message(self, *args):
        pass


def test_grammar_check_asks_a_server_and_points_back_to_the_markdown(study):
    server = _serve(LanguageTool)
    try:
        served = study.with_env(LANGUAGETOOL_URL=_url(server))
        report = served.call("grammar_check", text="# Title\n\nSee **teh** end.", language="en-US")
    finally:
        server.shutdown()
    assert (report["available"], report["backend"], report["total_hits"]) == (True, "server", 1)
    assert (report["hits"][0]["line"], report["hits"][0]["column"], report["hits"][0]["text"]) == (3, 7, "teh")


def test_grammar_check_says_what_is_missing(study, tmp_path):
    bare = study.with_env(LANGUAGETOOL_URL="", LANGUAGETOOL_HOME="", PATH=str(tmp_path))
    report = bare.call("grammar_check", text="text", language="en-US")
    assert report["available"] is False
    assert "LANGUAGETOOL_URL" in report["reason"] and "LANGUAGETOOL_HOME" in report["reason"]
    homed = bare.with_env(LANGUAGETOOL_HOME=str(tmp_path))
    assert "java" in homed.call("grammar_check", text="t", language="es")["reason"]
    tools = tmp_path / "bin"
    _command(tools, "java", "print('{}')\n")
    found_java = study.with_env(LANGUAGETOOL_URL="", LANGUAGETOOL_HOME=str(tmp_path), PATH=str(tools))
    assert JAR in found_java.call("grammar_check", text="t", language="es")["reason"]
    summary = bare.call("final_check", text="It is important to note that we delve into it. Short.", language="en-US")
    assert summary["writing"]["score"] < 100 and summary["grammar"]["available"] is False
    assert summary["summary"].startswith("writing ") and "grammar not checked" in summary["summary"]


def test_grammar_check_runs_the_command_line(study, tmp_path):
    (tmp_path / JAR).write_bytes(b"")
    payload = {"software": {"version": "6.6"}, "language": {"code": "en-US"},
               "matches": [{"offset": 0, "length": 4, "message": "m", "replacements": [],
                            "rule": {"id": "R", "category": {"id": "TYPOS"}}}]}
    script = (
        "import json, sys\nfrom pathlib import Path\n"
        f"Path({str(tmp_path / 'argv.json')!r}).write_text(json.dumps(sys.argv[1:]))\n"
        f"print(json.dumps({payload!r}))\n"
    )
    _command(tmp_path / "bin", "java", script)
    path = str(tmp_path / "bin") + os.pathsep + os.environ["PATH"]
    env = {"LANGUAGETOOL_URL": "", "LANGUAGETOOL_HOME": str(tmp_path), "PATH": path}
    report = study.with_env(**env).call("grammar_check", text="Hello world", language="en-US")
    assert report["available"] and report["backend"] == "commandline"
    assert (report["total_hits"], report["by_category"], report["languagetool"]) == (1, {"TYPOS": 1}, "6.6")
    assert report["hits"][0]["text"] == "Hell"
    argv = json.loads((tmp_path / "argv.json").read_text())
    assert argv[:2] == ["-jar", str(tmp_path / JAR)] and argv[2:6] == ["-l", "en-US", "--json", "--clean-overlapping"]


def test_check_links_never_opens_private_hosts_or_credentials(study, tmp_path):
    (tmp_path / "refs.bib").write_text("@misc{a,\n  url = {http://localhost:8080/a}\n}\n", encoding="utf-8")
    report = study.call("check_links", text="ftp://x.example/a https://user:pw@host.example/b", path=str(tmp_path))
    assert "ftp://x.example/a" not in json.dumps(report)
    assert report["checked"] == 0 and report["failing"] == []
    assert report["skipped"] == [
        {"url": "https://host.example/b", "reason": "carries credentials"},
        {"url": "http://localhost:8080/a", "reason": "not a public host"},
    ]


def test_to_pdf_says_how_to_get_a_converter_when_there_is_none(study, tmp_path):
    source = tmp_path / "essay.docx"
    source.write_bytes(b"docx")
    bare = study.with_env(GOTENBERG_URL="", PATH=str(tmp_path))
    report = bare.call("to_pdf", path=str(source))
    assert report["available"] is False and "gotenberg_url" in report["reason"]
    assert "error" in bare.call("to_pdf", path=str(tmp_path / "missing.docx"))
    already = tmp_path / "done.PDF"
    already.write_bytes(b"%PDF-1.4 original")
    assert "already a PDF" in bare.call("to_pdf", path=str(already))["error"]
    assert already.read_bytes() == b"%PDF-1.4 original"


@pytest.mark.parametrize("skip", [True, False])
def test_to_pdf_posts_the_file_to_gotenberg_and_counts_the_pages(study, tmp_path, skip):
    answer = _pdf(tmp_path / "answer.pdf", [["one"], ["two"]]).read_bytes()
    received: dict[str, bytes] = {}

    class Gotenberg(BaseHTTPRequestHandler):
        def do_POST(self):
            received["path"] = self.path.encode()
            received["body"] = self.rfile.read(int(self.headers["Content-Length"]))
            self.send_response(200)
            self.send_header("Content-Type", "application/pdf")
            self.end_headers()
            self.wfile.write(answer)

        def log_message(self, *args):
            pass

    server = _serve(Gotenberg)
    source = tmp_path / "essay.docx"
    source.write_bytes(b"docx bytes")
    try:
        report = study.with_env(GOTENBERG_URL=_url(server)).call(
            "to_pdf", path=str(source), out_dir=str(tmp_path / "out"), skip_empty_pages=skip,
        )
    finally:
        server.shutdown()
    target = str(tmp_path / "out" / "essay.pdf")
    assert report == {"path": target, "converter": "gotenberg", "pages": 2, "skip_empty_pages": skip}
    assert received["path"] == b"/forms/libreoffice/convert"
    assert f'name="skipEmptyPages"\r\n\r\n{str(skip).lower()}\r\n'.encode() in received["body"]
    assert b'filename="essay.docx"' in received["body"] and b"docx bytes" in received["body"]


def test_to_pdf_asks_libreoffice_to_keep_or_skip_empty_pages(study, tmp_path):
    script = (
        "import json, sys\nfrom pathlib import Path\nfrom reportlab.pdfgen import canvas\n"
        f"Path({str(tmp_path / 'argv.json')!r}).write_text(json.dumps(sys.argv[1:]))\n"
        "folder = Path(sys.argv[sys.argv.index('--outdir') + 1])\n"
        "page = canvas.Canvas(str(folder / (Path(sys.argv[-1]).stem + '.pdf')))\npage.showPage()\npage.save()\n"
    )
    _command(tmp_path / "bin", "soffice", script)
    source = tmp_path / "deck.pptx"
    source.write_bytes(b"pptx")
    env = {"GOTENBERG_URL": "", "PATH": str(tmp_path / "bin") + os.pathsep + os.environ["PATH"]}
    report = study.with_env(**env).call("to_pdf", path=str(source), skip_empty_pages=False)
    assert (report["converter"], report["pages"]) == ("libreoffice", 1) and (tmp_path / "deck.pdf").is_file()
    argv = json.loads((tmp_path / "argv.json").read_text())
    export = 'pdf:writer_pdf_Export:{"IsSkipEmptyPages":{"type":"boolean","value":"false"}}'
    assert argv[:3] == ["--headless", "--convert-to", export]
