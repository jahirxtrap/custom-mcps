"""One self-contained HTML file from a mockup and every local or remote resource it loads."""
from __future__ import annotations

import base64
import bisect
import os
import re
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from html.parser import HTMLParser
from pathlib import Path
from typing import Any
from xml.etree import ElementTree

from .fetch import FetchError, fetch

_MIME = {
    ".css": "text/css", ".js": "text/javascript", ".mjs": "text/javascript", ".cjs": "text/javascript",
    ".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif",
    ".webp": "image/webp", ".avif": "image/avif", ".ico": "image/x-icon", ".cur": "image/x-icon", ".bmp": "image/bmp",
    ".woff2": "font/woff2", ".woff": "font/woff", ".ttf": "font/ttf", ".otf": "font/otf",
    ".eot": "application/vnd.ms-fontobject",
}
_SIGNATURES = (
    (b"\x89PNG\r\n\x1a\n", "image/png"), (b"\xff\xd8\xff", "image/jpeg"), (b"GIF8", "image/gif"),
    (b"wOF2", "font/woff2"), (b"wOFF", "font/woff"), (b"OTTO", "font/otf"), (b"\x00\x01\x00\x00", "font/ttf"),
    (b"true", "font/ttf"), (b"\x00\x00\x01\x00", "image/x-icon"), (b"BM", "image/bmp"),
)
_FONT_MIMES = ("font/", "application/vnd.ms-fontobject", "application/font", "application/x-font")
_NOUNS = {
    "stylesheet": "a stylesheet", "script": "a script", "image": "an image", "sprite": "an SVG sprite",
    "asset": "a font or an image",
}
_SKIP = ("data:", "javascript:", "about:", "blob:", "mailto:", "tel:")
_HINTS = {"preconnect", "dns-prefetch", "preload", "prefetch", "modulepreload", "prerender"}
_ICON_RELS = {"icon", "apple-touch-icon", "apple-touch-icon-precomposed", "mask-icon"}
_NAVIGATION = {"a", "area", "form", "base"}
_MEDIA = {"video", "audio", "source", "track", "iframe", "embed"}
_SCRIPT_DROPPED = {"src", "defer", "integrity", "crossorigin", "referrerpolicy", "fetchpriority", "charset"}
_CSS_COMMENT = re.compile(r"/\*.*?\*/", re.DOTALL)
_IMPORT = re.compile(
    r"""@import\s+(?:url\(\s*(['"]?)(?P<u>[^'")]+)\1\s*\)|(['"])(?P<q>[^'"]+)\3)\s*(?P<rest>[^;]*);""", re.IGNORECASE
)
_IMPORT_TAIL = re.compile(r"@import\s*$", re.IGNORECASE)
_URL = re.compile(r"""url\(\s*(?:"(?P<d>[^"]*)"|'(?P<s>[^']*)'|(?P<b>[^)\s'"]*))\s*\)""", re.IGNORECASE)
_DATA_URL = re.compile(r"""url\(\s*['"]?data:[^)]*\)""", re.IGNORECASE)
_CHARSET = re.compile(r"""@charset\s+["'][^"']*["']\s*;""", re.IGNORECASE)
_FONT_FACE = re.compile(r"@font-face\s*\{[^}]*\}", re.IGNORECASE)
_UNICODE_RANGE = re.compile(r"unicode-range\s*:\s*([^;}]+)", re.IGNORECASE)
_LAYER = re.compile(r"\blayer(?:\(([^)]*)\))?", re.IGNORECASE)
_SUPPORTS = re.compile(r"\bsupports\(((?:[^()]|\([^()]*\))*)\)", re.IGNORECASE)
_SVG_NS = "http://www.w3.org/2000/svg"
_XLINK_NS = "http://www.w3.org/1999/xlink"
_SVG_TAGS = {
    "svg", "g", "a", "defs", "symbol", "use", "path", "circle", "ellipse", "line", "polyline", "polygon", "rect",
    "text", "tspan", "textPath", "title", "desc", "linearGradient", "radialGradient", "stop", "clipPath", "mask",
    "pattern", "marker", "filter", "feBlend", "feColorMatrix", "feComponentTransfer", "feComposite",
    "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feDropShadow", "feFlood",
    "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur", "feMerge", "feMergeNode", "feMorphology",
    "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence",
}
_NETWORK_PATH = "network:"
_NOT_LOCAL = "unsupported:"
_DTD = re.compile(rb"<!(?:DOCTYPE|ENTITY)", re.IGNORECASE)
ElementTree.register_namespace("", _SVG_NS)
ElementTree.register_namespace("xlink", _XLINK_NS)
_DYNAMIC = re.compile(
    r"(?<![\w$])(?P<call>fetch|import|importScripts)\s*\(|\bnew\s+(?P<worker>(?:Shared)?Worker)\s*\(|"
    r"\b(?P<xhr>XMLHttpRequest)\b"
)
_STATIC_IMPORT = re.compile(
    r"""(?m)^\s*(?:import\s*(?:[\w$*{}\s,]+?\s*from\s*)?|export\s*(?:\*(?:\s+as\s+[\w$]+)?|\{[^}]*\})\s*from\s*)"""
    r"""["']([^"']+)["']"""
)
_ASSET_LITERAL = re.compile(
    r"""(["'`])((?:\.{1,2}/)?[\w-]+(?:/[\w.-]+)*\.(?:png|jpe?g|gif|webp|avif|svg|ico|woff2?|ttf|otf|css|m?js|json))\1""",
    re.IGNORECASE,
)
_DEPTH = 8
_MAX_KB = 2048
_SPRITE_SHEET = (
    '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" aria-hidden="true" '
    'style="position:absolute;width:0;height:0;overflow:hidden">{}</svg>'
)


def _remote(location: str) -> bool:
    return location.startswith(("http://", "https://"))


def _skipped(ref: str | None) -> bool:
    value = (ref or "").strip()
    return not value or value.startswith("#") or value.lower().startswith(_SKIP)


def _suffix(location: str) -> str:
    path = urllib.parse.urlsplit(location).path if _remote(location) else location
    return Path(path).suffix.lower()


def _sniff(data: bytes) -> str | None:
    for signature, mime in _SIGNATURES:
        if data.startswith(signature):
            return mime
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp"
    if data[4:12] in (b"ftypavif", b"ftypavis"):
        return "image/avif"
    head = data[:1024].lstrip().lower()
    if head.startswith(b"<svg") or (head.startswith(b"<?xml") and b"<svg" in head):
        return "image/svg+xml"
    return None


def _mime(suffix: str, data: bytes, served: str) -> str:
    return _MIME.get(suffix) or _sniff(data) or served.split(";")[0].strip().lower() or "application/octet-stream"


def _accepts(kind: str, mime: str) -> bool:
    if kind == "stylesheet":
        return mime == "text/css"
    if kind == "script":
        return "javascript" in mime or "ecmascript" in mime
    if kind == "sprite":
        return mime == "image/svg+xml"
    if kind == "image":
        return mime.startswith("image/")
    return mime.startswith(("image/", *_FONT_MIMES))


def _escape(value: str) -> str:
    return value.replace("&", "&amp;").replace('"', "&quot;")


def _guard(content: str, tag: str) -> str:
    return re.sub(rf"</({tag})", r"<\\/\1", content, flags=re.IGNORECASE)


def _opening(name: str, pairs: list[tuple[str, str | None]]) -> str:
    parts = [name, *(key if value is None else f'{key}="{_escape(value)}"' for key, value in pairs)]
    return f"<{' '.join(parts)}>"


def _set_attr(raw: str, name: str, value: str) -> str:
    pattern = re.compile(rf"""(?<![\w:-]){re.escape(name)}\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+)""", re.IGNORECASE)
    return pattern.sub(lambda _: f'{name}="{_escape(value)}"', raw, count=1)


def _candidates(srcset: str) -> list[tuple[str, str]]:
    found: list[tuple[str, str]] = []
    position, size = 0, len(srcset)
    while position < size:
        while position < size and (srcset[position].isspace() or srcset[position] == ","):
            position += 1
        start = position
        while position < size and not srcset[position].isspace():
            position += 1
        url = srcset[start:position]
        if url.endswith(","):
            found.append((url.rstrip(","), ""))
            continue
        start = position
        depth = 0
        while position < size and (srcset[position] != "," or depth):
            depth += {"(": 1, ")": -1}.get(srcset[position], 0)
            position += 1
        if url:
            found.append((url, srcset[start:position].strip()))
    return found


def _outside_comments(text: str, pattern: re.Pattern[str], replace) -> str:
    spans = [match.span() for match in _CSS_COMMENT.finditer(text)]
    starts = [start for start, _ in spans]

    def guarded(match: re.Match[str]) -> str:
        index = bisect.bisect_right(starts, match.start()) - 1
        if index >= 0 and match.start() < spans[index][1]:
            return match.group(0)
        return replace(match)

    return pattern.sub(guarded, text)


def _css_refs(css: str) -> list[str]:
    clean = _CSS_COMMENT.sub("", css)
    imports = [match.group("u") or match.group("q") for match in _IMPORT.finditer(clean)]
    urls = [match.group("d") or match.group("s") or match.group("b") for match in _URL.finditer(_IMPORT.sub("", clean))]
    return imports + urls


def _unicode_ranges(block: str) -> list[tuple[int, int]] | None:
    declared = _UNICODE_RANGE.search(block)
    if not declared:
        return None
    ranges: list[tuple[int, int]] = []
    try:
        for part in declared.group(1).split(","):
            token = part.strip().upper().removeprefix("U+")
            if "?" in token:
                ranges.append((int(token.replace("?", "0"), 16), int(token.replace("?", "F"), 16)))
            elif "-" in token:
                low, high = token.split("-", 1)
                ranges.append((int(low, 16), int(high, 16)))
            elif token:
                ranges.append((int(token, 16), int(token, 16)))
    except ValueError:
        return None
    return ranges


def _covers(codepoints: list[int], ranges: list[tuple[int, int]]) -> bool:
    for low, high in ranges:
        index = bisect.bisect_left(codepoints, low)
        if index < len(codepoints) and codepoints[index] <= high:
            return True
    return False


def _scrub(element: ElementTree.Element, removed: list[str]) -> None:
    for child in list(element):
        tag = child.tag if isinstance(child.tag, str) else ""
        local = tag.rsplit("}", 1)[-1]
        if not tag.startswith(f"{{{_SVG_NS}}}") or local not in _SVG_TAGS:
            removed.append(f"<{local or 'node'}>")
            element.remove(child)
            continue
        for name in list(child.attrib):
            attribute = name.rsplit("}", 1)[-1].lower()
            value = child.attrib[name].strip()
            if attribute.startswith("on") or (attribute == "href" and not value.startswith("#")):
                removed.append(f"{attribute}=")
                del child.attrib[name]
        _scrub(child, removed)


def _sprite_markup(data: bytes) -> tuple[str, set[str], list[str]] | None:
    """A sprite's drawable elements, its ids and what was stripped; scripts, handlers and DTDs never pass."""
    if _DTD.search(data):
        return None
    try:
        root = ElementTree.fromstring(data)
    except ElementTree.ParseError:
        return None
    if root.tag != f"{{{_SVG_NS}}}svg":
        return None
    removed: list[str] = []
    _scrub(root, removed)
    ids = {element.get("id") for element in root.iter() if element.get("id")}
    markup = "".join(ElementTree.tostring(child, encoding="unicode") for child in root)
    return markup, ids, removed


def _wrap(css: str, condition: str) -> str:
    rest = condition.strip()
    layer = _LAYER.search(rest)
    supports = _SUPPORTS.search(rest)
    media = _SUPPORTS.sub("", _LAYER.sub("", rest)).strip()
    if media:
        css = f"@media {media} {{\n{css}\n}}"
    if supports:
        css = f"@supports ({supports.group(1)}) {{\n{css}\n}}"
    if layer:
        css = f"@layer {layer.group(1) or ''} {{\n{css}\n}}"
    return css


@dataclass
class _Tag:
    name: str
    attrs: dict[str, str | None]
    pairs: list[tuple[str, str | None]]
    start: int
    end: int
    raw: str
    svg_root: int | None
    inner: tuple[int, int] | None = None
    close: int | None = None


class _Scanner(HTMLParser):
    def __init__(self, text: str) -> None:
        super().__init__(convert_charrefs=False)
        self.text = text
        self.lines = [0, *(match.end() for match in re.finditer("\n", text))]
        self.tags: list[_Tag] = []
        self.pending: dict[str, _Tag] = {}
        self.svg: list[int] = []
        self.body_open: int | None = None
        self.body_close: int | None = None

    def _index(self) -> int:
        line, column = self.getpos()
        return self.lines[line - 1] + column

    def _add(self, name: str, attrs: list[tuple[str, str | None]], void: bool) -> None:
        start = self._index()
        raw = self.get_starttag_text() or ""
        tag = _Tag(name, dict(attrs), attrs, start, start + len(raw), raw, self.svg[0] if self.svg else None)
        self.tags.append(tag)
        if name in ("script", "style") and not void:
            self.pending[name] = tag
        if name == "svg" and not void:
            self.svg.append(start)
        if name == "body" and self.body_open is None:
            self.body_open = tag.end

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self._add(tag, attrs, False)

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self._add(tag, attrs, True)

    def handle_endtag(self, tag: str) -> None:
        start = self._index()
        if tag in self.pending:
            item = self.pending.pop(tag)
            item.inner = (item.end, start)
            item.close = (self.text.find(">", start) + 1) or len(self.text)
        elif tag == "svg" and self.svg:
            self.svg.pop()
        elif tag == "body":
            self.body_close = start


def _scan(text: str) -> _Scanner:
    scanner = _Scanner(text)
    scanner.feed(text)
    scanner.close()
    return scanner


def _rel(tag: _Tag) -> set[str]:
    return set((tag.attrs.get("rel") or "").lower().split())


def _is_stylesheet(tag: _Tag) -> bool:
    rel = _rel(tag)
    as_style = "preload" in rel and (tag.attrs.get("as") or "").lower() == "style"
    return ("stylesheet" in rel and "alternate" not in rel) or as_style


@dataclass
class _Asset:
    data: bytes
    mime: str
    base: str
    origin: str
    location: str


@dataclass
class _Report:
    root: Path
    embedded: dict[str, dict[str, Any]] = field(default_factory=dict)
    failed: dict[str, dict[str, str]] = field(default_factory=dict)
    warnings: list[dict[str, Any]] = field(default_factory=list)
    dropped: list[dict[str, str]] = field(default_factory=list)
    kept: set[str] = field(default_factory=set)
    unused: set[str] = field(default_factory=set)
    faces_dropped: int = 0

    def label(self, location: str) -> str:
        if _remote(location):
            return location
        path = Path(location)
        return path.relative_to(self.root).as_posix() if path.is_relative_to(self.root) else location

    def embed(self, kind: str, asset: _Asset) -> None:
        entry = self.embedded.setdefault(
            asset.location,
            {"ref": self.label(asset.location), "kind": kind, "from": asset.origin, "mime": asset.mime,
             "bytes": len(asset.data), "uses": 0},
        )
        entry["uses"] += 1

    def fail(self, location: str, reason: str) -> None:
        self.failed.setdefault(location, {"ref": self.label(location), "reason": reason})

    def warn(self, file: str, line: int, reason: str, ref: str | None = None) -> None:
        self.warnings.append({"file": file, "line": line, "reason": reason, **({"ref": ref} if ref else {})})
        if ref:
            self.kept.add(ref)


class _Loader:
    def __init__(self, root: Path, remote: bool, max_bytes: int, report: _Report) -> None:
        self.root = root
        self.remote = remote
        self.max_bytes = max_bytes
        self.report = report
        self.cache: dict[str, tuple[bytes, str, str, str] | str] = {}

    def locate(self, ref: str, base: str) -> str:
        value = ref.strip().replace("\\", "/")
        if value.startswith("//"):
            return f"https:{value}"
        parts = urllib.parse.urlsplit(value)
        scheme = parts.scheme.lower()
        if scheme in ("http", "https"):
            return value
        if _remote(base):
            return urllib.parse.urljoin(base, value)
        if scheme == "file":
            if parts.netloc and parts.netloc.lower() != "localhost":
                return _NETWORK_PATH + value
            return os.path.normpath(urllib.request.url2pathname(parts.path))
        if scheme:
            return _NOT_LOCAL + value
        path = urllib.parse.unquote(parts.path)
        anchor = str(self.root) if path.startswith("/") else os.path.dirname(base)
        return os.path.normpath(os.path.join(anchor, path.lstrip("/")))

    def inside(self, location: str) -> tuple[Path | None, str]:
        """The local file a location names, checked by its text before the disk is ever touched."""
        if location.startswith(_NETWORK_PATH):
            return None, "a network path"
        if location.startswith(_NOT_LOCAL):
            return None, "not a local path"
        candidate = Path(location)
        if not candidate.is_absolute() or not candidate.is_relative_to(self.root):
            return None, "outside the mockup's folder"
        resolved = candidate.resolve()
        if not resolved.is_relative_to(self.root):
            return None, "outside the mockup's folder"
        return resolved, ""

    def _read(self, location: str) -> tuple[bytes, str, str, str] | str:
        if _remote(location):
            if not self.remote:
                return "remote resources are off"
            try:
                data, served, final = fetch(location, self.max_bytes)
            except FetchError as error:
                return str(error)
            return data, served, final, "remote"
        path, reason = self.inside(location)
        if path is None:
            return reason
        if not path.is_file():
            return "not found"
        return path.read_bytes(), "", location, "local"

    def load(self, ref: str, base: str, kind: str) -> _Asset | None:
        location = self.locate(ref, base)
        if location not in self.cache:
            self.cache[location] = self._read(location)
        read = self.cache[location]
        if isinstance(read, str):
            self.report.fail(location, read)
            return None
        data, served, final, origin = read
        mime = _mime(_suffix(final) or _suffix(location), data, served)
        if not _accepts(kind, mime):
            self.report.fail(location, f"not {_NOUNS[kind]} ({mime})")
            return None
        return _Asset(data, mime, final, origin, location)


class _Bundler:
    def __init__(self, loader: _Loader, characters: set[str], assets: bool = True) -> None:
        self.loader = loader
        self.report = loader.report
        self.codepoints = sorted(ord(character) for character in characters)
        self.assets = assets
        self.uris: dict[str, str] = {}

    def uri(self, asset: _Asset) -> str:
        if asset.location not in self.uris:
            self.uris[asset.location] = f"data:{asset.mime};base64,{base64.b64encode(asset.data).decode('ascii')}"
        return self.uris[asset.location]

    def keep(self, token: str, ref: str, location: str) -> str:
        kept = location if _remote(location) else ref
        self.report.kept.add(kept)
        return token.replace(ref, kept, 1)

    def css(self, text: str, base: str, depth: int = 0, seen: frozenset[str] = frozenset()) -> str:
        text = self._imports(_CHARSET.sub("", text), base, depth, seen | {base})
        if not self.assets:
            return text
        return self._urls(self._faces(text), base)

    def _imports(self, text: str, base: str, depth: int, seen: frozenset[str]) -> str:
        def inline(match: re.Match[str]) -> str:
            ref = match.group("u") or match.group("q") or ""
            if _skipped(ref):
                return match.group(0)
            location = self.loader.locate(ref, base)
            if location in seen or depth >= _DEPTH:
                self.report.fail(location, "import cycle or nesting too deep")
                return self.keep(match.group(0), ref, location)
            asset = self.loader.load(ref, base, "stylesheet")
            if asset is None:
                return self.keep(match.group(0), ref, location)
            self.report.embed("stylesheet", asset)
            inner = self.css(asset.data.decode("utf-8", "replace"), asset.base, depth + 1, seen)
            return _wrap(inner, match.group("rest"))

        return _outside_comments(text, _IMPORT, inline)

    def _faces(self, text: str) -> str:
        def keep(match: re.Match[str]) -> str:
            ranges = _unicode_ranges(match.group(0))
            if ranges is None or _covers(self.codepoints, ranges):
                return match.group(0)
            self.report.faces_dropped += 1
            self.report.unused.update(ref.strip() for ref in _css_refs(match.group(0)))
            return ""

        return _outside_comments(text, _FONT_FACE, keep)

    def _urls(self, text: str, base: str) -> str:
        def embed(match: re.Match[str]) -> str:
            ref = match.group("d") or match.group("s") or match.group("b") or ""
            if _skipped(ref) or _IMPORT_TAIL.search(text, max(0, match.start() - 16), match.start()):
                return match.group(0)
            asset = self.loader.load(ref, base, "asset")
            if asset is None:
                return self.keep(match.group(0), ref, self.loader.locate(ref, base))
            self.report.embed("font" if asset.mime.startswith(_FONT_MIMES) else "image", asset)
            return f"url({self.uri(asset)})"

        return _outside_comments(text, _URL, embed)


def _characters(text: str, scan: _Scanner, loader: _Loader, base: str) -> set[str]:
    characters = set(text)
    for tag in scan.tags:
        if tag.name == "script":
            ref, kind = tag.attrs.get("src"), "script"
        elif tag.name == "link" and _is_stylesheet(tag):
            ref, kind = tag.attrs.get("href"), "stylesheet"
        else:
            continue
        if ref and not _skipped(ref) and not _remote(loader.locate(ref, base)):
            asset = loader.load(ref, base, kind)
            if asset:
                characters |= set(asset.data.decode("utf-8", "replace"))
    return characters


class _Page:
    def __init__(self, text: str, scan: _Scanner, bundler: _Bundler, source: Path) -> None:
        self.text = text
        self.scan = scan
        self.bundler = bundler
        self.loader = bundler.loader
        self.report = bundler.report
        self.base = str(source)
        self.name = source.name
        self.edits: list[tuple[int, int, str]] = []
        self.tail: list[str] = []
        self.sprites: dict[str, tuple[str, set[str]]] = {}
        self.sheet: dict[str, str] = {}
        self.sprite_anchor: int | None = None

    def line(self, index: int) -> int:
        return bisect.bisect_right(self.scan.lines, index)

    def build(self) -> str:
        for tag in self.scan.tags:
            if tag.name == "link":
                self._link(tag)
            elif tag.name == "script":
                self._script(tag)
            elif tag.name == "style" and tag.inner:
                start, end = tag.inner
                self.edits.append((start, end, _guard(self.bundler.css(self.text[start:end], self.base), "style")))
            else:
                self._attributes(tag)
        if self.sheet:
            anchor = self.scan.body_open if self.scan.body_open is not None else self.sprite_anchor
            self.edits.append((anchor, anchor, _SPRITE_SHEET.format("".join(self.sheet.values()))))
        if self.tail:
            anchor = self.scan.body_close if self.scan.body_close is not None else len(self.text)
            self.edits.append((anchor, anchor, "".join(self.tail)))
        parts: list[str] = []
        cursor = 0
        for start, end, replacement in sorted(self.edits, key=lambda edit: (edit[0], edit[1])):
            parts.extend((self.text[cursor:start], replacement))
            cursor = max(cursor, end)
        parts.append(self.text[cursor:])
        return "".join(parts)

    def _image(self, ref: str, kind: str = "image") -> str | None:
        if _skipped(ref):
            return None
        asset = self.loader.load(ref, self.base, "image")
        if asset is None:
            self.report.kept.add(ref)
            return None
        self.report.embed(kind, asset)
        return self.bundler.uri(asset)

    def _srcset(self, value: str) -> str:
        rebuilt = []
        for url, descriptor in _candidates(value):
            embedded = self._image(url) or url
            rebuilt.append(f"{embedded} {descriptor}".strip())
        return ", ".join(rebuilt)

    def _sprite(self, tag: _Tag, value: str) -> str | None:
        if _skipped(value):
            return None
        ref, _, fragment = value.partition("#")
        if not fragment:
            self.report.warn(self.name, self.line(tag.start), "<use> names a whole file, not a symbol", value)
            return None
        asset = self.loader.load(ref, self.base, "sprite")
        if asset is None:
            self.report.kept.add(value)
            return None
        if asset.location not in self.sprites:
            cleaned = _sprite_markup(asset.data)
            if cleaned is None:
                self.report.fail(asset.location, "not a well-formed SVG without a DTD")
                self.report.kept.add(value)
                return None
            markup, ids, removed = cleaned
            self.sprites[asset.location] = (markup, ids)
            if removed:
                reason = f"removed from the sprite before inlining: {', '.join(sorted(set(removed)))}"
                self.report.warn(self.report.label(asset.location), 1, reason)
        markup, ids = self.sprites[asset.location]
        if fragment not in ids:
            self.report.fail(asset.location, f"no #{fragment} in the sprite")
            self.report.kept.add(value)
            return None
        self.sheet.setdefault(asset.location, markup)
        self.report.embed("sprite", asset)
        if self.sprite_anchor is None:
            self.sprite_anchor = tag.svg_root if tag.svg_root is not None else tag.start
        return f"#{fragment}"

    def _attribute(self, tag: _Tag, key: str, value: str) -> str | None:
        name = tag.name
        if key == "style" and "url(" in value.lower():
            return self.bundler.css(value, self.base)
        if key == "srcset" and name in ("img", "source"):
            return self._srcset(value)
        image_input = name == "input" and (tag.attrs.get("type") or "").lower() == "image"
        if (key == "src" and (name == "img" or image_input)) or (key == "poster" and name == "video"):
            return self._image(value)
        if key in ("href", "xlink:href") and name == "image":
            return self._image(value)
        if key in ("href", "xlink:href") and name == "use":
            return self._sprite(tag, value)
        if (key == "src" and name in _MEDIA) or (key == "data" and name == "object"):
            if not _skipped(value):
                self.report.warn(self.name, self.line(tag.start), f"<{name}> is not bundled", value)
        return None

    def _attributes(self, tag: _Tag) -> None:
        changed = tag.raw
        for key, value in tag.pairs:
            if value is None:
                continue
            replacement = self._attribute(tag, key, value)
            if replacement is not None and replacement != value:
                changed = _set_attr(changed, key, replacement)
        if changed != tag.raw:
            self.edits.append((tag.start, tag.end, changed))

    def _link(self, tag: _Tag) -> None:
        rel = _rel(tag)
        href = tag.attrs.get("href")
        if _skipped(href):
            return
        if _is_stylesheet(tag):
            asset = self.loader.load(href, self.base, "stylesheet")
            if asset is None:
                self.report.kept.add(href)
                return
            self.report.embed("stylesheet", asset)
            css = self.bundler.css(asset.data.decode("utf-8", "replace"), asset.base)
            media = tag.attrs.get("media")
            opening = f'<style media="{_escape(media)}">' if media else "<style>"
            self.edits.append((tag.start, tag.end, f"{opening}{_guard(css, 'style')}</style>"))
        elif rel & _HINTS:
            self.edits.append((tag.start, tag.end, ""))
            self.report.dropped.append({"ref": href, "reason": "resource hint, pointless once everything is inline"})
        elif rel & _ICON_RELS:
            embedded = self._image(href, "icon")
            if embedded:
                self.edits.append((tag.start, tag.end, _set_attr(tag.raw, "href", embedded)))
        elif "manifest" in rel or "stylesheet" in rel:
            reason = f'<link rel="{" ".join(sorted(rel))}"> is not bundled'
            self.report.warn(self.name, self.line(tag.start), reason, href)

    def _scripted(self, code: str, label: str, offset: int, module: bool) -> bool:
        def line(index: int) -> int:
            return offset + code.count("\n", 0, index) + 1

        for match in _DYNAMIC.finditer(code):
            call = match.group("call") or match.group("worker")
            what = f"{call}()" if call else match.group("xhr")
            self.report.warn(label, line(match.start()), f"{what} at runtime, left as is")
        imports = list(_STATIC_IMPORT.finditer(code)) if module else []
        specifiers = {match.start(1) for match in imports}
        for match in _ASSET_LITERAL.finditer(code):
            location = self.loader.locate(match.group(2), self.base)
            path = None if _remote(location) else self.loader.inside(location)[0]
            if match.start(2) not in specifiers and path is not None and path.is_file():
                reason = f"{match.group(2)} is loaded by a script at runtime, left as is"
                self.report.warn(label, line(match.start(2)), reason)
        for match in imports:
            self.report.warn(label, line(match.start(1)), f"module imports {match.group(1)}, so it stays a reference")
        return bool(imports)

    def _script(self, tag: _Tag) -> None:
        src = tag.attrs.get("src")
        module = (tag.attrs.get("type") or "").strip().lower() == "module"
        if src is None:
            if tag.inner:
                start, end = tag.inner
                self._scripted(self.text[start:end], self.name, self.line(start) - 1, module)
            return
        if _skipped(src) or tag.close is None:
            return
        asset = self.loader.load(src, self.base, "script")
        if asset is None:
            self.report.kept.add(src)
            return
        code = asset.data.decode("utf-8", "replace")
        label = self.report.label(asset.location)
        if asset.origin == "local":
            imports = self._scripted(code, label, 0, module)
        else:
            imports = module and bool(_STATIC_IMPORT.search(code))
            if imports:
                self.report.warn(label, 1, "module imports other modules, so it stays a reference")
        if imports:
            self.report.kept.add(src)
            return
        self.report.embed("script", asset)
        dropped = _SCRIPT_DROPPED if module else _SCRIPT_DROPPED | {"async"}
        element = f"{_opening('script', [pair for pair in tag.pairs if pair[0] not in dropped])}"
        element += f"{_guard(code, 'script')}</script>"
        if not module and ("defer" in tag.attrs or "async" in tag.attrs):
            self.edits.append((tag.start, tag.close, ""))
            self.tail.append(element)
        else:
            self.edits.append((tag.start, tag.close, element))


def leftovers(text: str) -> list[dict[str, str]]:
    """Every reference a page still loads from outside itself, with the element that holds it."""
    scan = _scan(text)
    found: list[dict[str, str]] = []

    def add(ref: str | None, where: str) -> None:
        if not _skipped(ref):
            found.append({"ref": ref.strip(), "in": where})

    for tag in scan.tags:
        attrs = tag.attrs
        if tag.name in _NAVIGATION:
            continue
        if tag.name == "link":
            rel = _rel(tag)
            if rel & (_ICON_RELS | {"stylesheet", "manifest"}) or _is_stylesheet(tag):
                add(attrs.get("href"), "<link>")
            continue
        for key in ("src", "poster"):
            add(attrs.get(key), f"<{tag.name}>")
        if tag.name == "object":
            add(attrs.get("data"), "<object>")
        if tag.name in ("use", "image"):
            add(attrs.get("href") or attrs.get("xlink:href"), f"<{tag.name}>")
        for url, _ in _candidates(attrs.get("srcset") or ""):
            add(url, f"<{tag.name} srcset>")
        for ref in _css_refs(attrs.get("style") or ""):
            add(ref, f"<{tag.name} style>")
        if tag.name == "style" and tag.inner:
            for ref in _css_refs(text[tag.inner[0]:tag.inner[1]]):
                add(ref, "<style>")
    return found


def collect_css(html: str, source: Path | None = None) -> str:
    """The CSS a mockup applies: style blocks, style attributes and local stylesheets with their imports."""
    scan = _scan(html)
    bundler = _Bundler(_Loader(source.parent, False, 0, _Report(source.parent)), set(), False) if source else None
    base = str(source) if source else ""
    parts: list[str] = []
    for tag in scan.tags:
        if tag.name == "style" and tag.inner:
            block = html[tag.inner[0]:tag.inner[1]]
            parts.append(bundler.css(block, base) if bundler else block)
        elif tag.name == "link" and bundler and _is_stylesheet(tag) and not _skipped(tag.attrs.get("href")):
            asset = bundler.loader.load(tag.attrs["href"], base, "stylesheet")
            if asset:
                parts.append(bundler.css(asset.data.decode("utf-8", "replace"), asset.base))
        if tag.attrs.get("style"):
            parts.append(f"{tag.attrs['style']};")
    return _DATA_URL.sub("url()", "\n".join(parts))


def bundle_mockup(
    mockup: str | Path, out: str | Path = "", remote: bool = True, max_kb: int = _MAX_KB, root: str | Path = ""
) -> dict[str, Any]:
    """Write one self-contained copy of a mockup with everything it loads inline, and verify it."""
    source = Path(mockup).resolve()
    if not source.is_file():
        raise FileNotFoundError(f"no mockup at {source}")
    folder = Path(root).resolve() if root else source.parent
    if not source.is_relative_to(folder):
        raise ValueError(f"the mockup is not under {folder}")
    target = Path(out).resolve() if out else source.with_name(f"{source.stem}.bundle.html")
    if target == source:
        raise ValueError("the output would overwrite the mockup")
    original = source.read_bytes()
    text = original.decode("utf-8-sig")
    report = _Report(folder)
    loader = _Loader(folder, remote, max_kb * 1024, report)
    scan = _scan(text)
    bundler = _Bundler(loader, _characters(text, scan, loader, str(source)))
    built = _Page(text, scan, bundler, source).build()
    written = bool(report.embedded)
    output = built if written else text
    encoded = output.encode("utf-8")
    if written:
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(encoded)
    left = leftovers(output)
    accounted = report.kept | report.unused
    unexplained = [item for item in left if item["ref"] not in accounted]
    return {
        "mockup": str(source),
        "out": str(target) if written else None,
        "written": written,
        "bytes": {
            "html": len(original),
            "assets": sum(entry["bytes"] for entry in report.embedded.values()),
            "bundle": len(encoded),
        },
        "embedded": list(report.embedded.values()),
        "font_faces_dropped": report.faces_dropped,
        "dropped": report.dropped,
        "warnings": report.warnings,
        "failed": list(report.failed.values()),
        "left": left,
        "verified": not unexplained,
        "unexplained": unexplained,
        "note": "One file that opens anywhere without its folder or a connection. Stylesheets (with their "
        "@import) and scripts are inlined; images, srcset candidates, favicons and CSS url() fonts and "
        "backgrounds become data URIs; an SVG sprite is copied into the page so <use> points at #id. Deferred "
        "and async classic scripts move to the end of <body>, where they run at the same point they would "
        "have. An @font-face whose unicode-range holds none of the mockup's characters is dropped before it "
        "is downloaded. Remote files are downloaded only when remote is on, from public hosts, each up to "
        "max_kb; local files only from under root and only web types (CSS, JS, images, fonts, SVG). Left as "
        "references and reported in warnings: module scripts that import other files, fetch(), import(), "
        "workers and XHR, files a script names at runtime, frames, media and manifests. left lists every "
        "reference the bundle still holds; verified means each one is accounted for in warnings or failed. "
        "Nothing is written when nothing could be embedded (bytes.bundle is then the mockup as it is), and "
        "the mockup itself is never touched.",
    }
