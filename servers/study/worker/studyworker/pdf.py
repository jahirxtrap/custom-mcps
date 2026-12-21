"""The text of every page of a PDF, read in-process by pdfium."""
from __future__ import annotations

from pypdfium2 import PdfDocument


def pdf_pages(path: str) -> list[str]:
    document = PdfDocument(path)
    try:
        return [page.get_textpage().get_text_bounded() for page in document]
    finally:
        document.close()
