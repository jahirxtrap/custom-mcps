"""Office documents to PDF through a Gotenberg server or a local LibreOffice."""
from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import urllib.error
import urllib.request
import uuid
from pathlib import Path
from typing import Any

from pypdfium2 import PdfDocument, PdfiumError

URL_VAR = "GOTENBERG_URL"
_ROUTE = "/forms/libreoffice/convert"
_SOFFICE = ("soffice", "libreoffice")
_TIMEOUT = 300
_EXPORT = 'pdf:writer_pdf_Export:{{"IsSkipEmptyPages":{{"type":"boolean","value":"{}"}}}}'


def _multipart(source: Path, fields: dict[str, str]) -> tuple[bytes, str]:
    boundary = uuid.uuid4().hex
    parts = [
        f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode()
        for name, value in fields.items()
    ]
    head = (
        f'--{boundary}\r\nContent-Disposition: form-data; name="files"; filename="{source.name}"\r\n'
        "Content-Type: application/octet-stream\r\n\r\n"
    )
    parts.append(head.encode() + source.read_bytes() + b"\r\n")
    parts.append(f"--{boundary}--\r\n".encode())
    return b"".join(parts), f"multipart/form-data; boundary={boundary}"


def _via_gotenberg(url: str, source: Path, target: Path, skip_empty: bool) -> None:
    body, kind = _multipart(source, {"skipEmptyPages": "true" if skip_empty else "false"})
    request = urllib.request.Request(url.rstrip("/") + _ROUTE, data=body, headers={"Content-Type": kind}, method="POST")
    with urllib.request.urlopen(request, timeout=_TIMEOUT) as response:
        target.write_bytes(response.read())


def _via_libreoffice(binary: str, source: Path, target: Path, skip_empty: bool) -> None:
    with tempfile.TemporaryDirectory() as folder:
        export = _EXPORT.format(str(skip_empty).lower())
        done = subprocess.run(
            [binary, "--headless", "--convert-to", export, "--outdir", folder, str(source)],
            capture_output=True, text=True, encoding="utf-8", errors="replace", stdin=subprocess.DEVNULL,
            timeout=_TIMEOUT,
        )
        produced = Path(folder) / f"{source.stem}.pdf"
        if done.returncode != 0 or not produced.is_file():
            detail = (done.stderr or done.stdout).strip().splitlines()
            raise RuntimeError(detail[-1] if detail else f"LibreOffice exited with {done.returncode}")
        shutil.move(str(produced), target)


def converter() -> dict[str, str]:
    url = os.environ.get(URL_VAR, "").strip()
    if url:
        return {"kind": "gotenberg", "where": url}
    binary = next((found for name in _SOFFICE if (found := shutil.which(name))), "")
    return {"kind": "libreoffice", "where": binary} if binary else {}


def _pages(target: Path) -> int | None:
    try:
        document = PdfDocument(target)
    except PdfiumError:
        return None
    try:
        return len(document)
    finally:
        document.close()


def to_pdf(path: str, out_dir: str = "", skip_empty_pages: bool = True) -> dict[str, Any]:
    """Convert a Word, PowerPoint or other office file to PDF next to it, or into out_dir."""
    source = Path(path)
    if not source.is_file():
        return {"error": f"{source} is not a file"}
    found = converter()
    if not found:
        return {
            "available": False,
            "reason": f"no converter: set the plugin option gotenberg_url ({URL_VAR}) to a Gotenberg server, "
            "or put LibreOffice's soffice on PATH; see toolkit('documents')",
        }
    target = (Path(out_dir) if out_dir else source.parent) / f"{source.stem}.pdf"
    target.parent.mkdir(parents=True, exist_ok=True)
    try:
        if found["kind"] == "gotenberg":
            _via_gotenberg(found["where"], source, target, skip_empty_pages)
        else:
            _via_libreoffice(found["where"], source, target, skip_empty_pages)
    except (OSError, RuntimeError, subprocess.SubprocessError, urllib.error.URLError) as error:
        return {"available": True, "converter": found["kind"], "error": str(error)}
    return {
        "path": str(target),
        "converter": found["kind"],
        "pages": _pages(target),
        "skip_empty_pages": skip_empty_pages,
    }
