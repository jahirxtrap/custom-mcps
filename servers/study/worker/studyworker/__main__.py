"""Run one task the study server sends as JSON on stdin and answer it as JSON on stdout."""
from __future__ import annotations

import json
import sys
from typing import Any

from .office import inspect_template
from .pdf import inspect_pdf, pdf_pages
from .render import render_document


def run(task: str, args: dict[str, Any]) -> Any:
    if task == "render_document":
        return render_document(args["spec"], args["target"], args["organizers"])
    if task == "template_inspect":
        return inspect_template(args["path"])
    if task == "pdf_pages":
        return pdf_pages(args["path"])
    if task == "document_inspect":
        return inspect_pdf(args["path"], args["pages"], args["text"], args["target"])
    raise ValueError(f"unknown task '{task}'")


def main() -> None:
    request = json.loads(sys.stdin.buffer.read().decode("utf-8"))
    answer_to = sys.stdout.buffer
    sys.stdout = sys.stderr
    try:
        answer = {"result": run(request["task"], request["args"])}
    except Exception as error:
        answer = {"error": str(error), "type": type(error).__name__}
    answer_to.write(json.dumps(answer).encode("utf-8"))
    answer_to.flush()


if __name__ == "__main__":
    main()
