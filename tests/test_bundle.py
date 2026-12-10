from __future__ import annotations

import pytest
from tokenkit import bundle, bundle_mockup, check_mockup, fetch, leftovers
from tokenkit.fetch import FetchError

PNG = b"\x89PNG\r\n\x1a\n" + b"\x00" * 16
WOFF2 = b"wOF2" + b"\x00" * 16
SPRITE = (
    '<?xml version="1.0"?>\n<svg xmlns="http://www.w3.org/2000/svg">'
    '<symbol id="bell" viewBox="0 0 24 24"><path d="M1 1h2"/></symbol></svg>'
)


def _write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(content, bytes):
        path.write_bytes(content)
    else:
        path.write_text(content, encoding="utf-8")


def _local_mockup(tmp_path):
    folder = tmp_path / "mock"
    _write(folder / "index.html", (
        "<!doctype html><html><head>\n"
        '<link rel="icon" href="img/icon.png">\n'
        '<link rel="preconnect" href="https://fonts.gstatic.com">\n'
        '<link rel="stylesheet" href="css/app.css" media="screen">\n'
        '<script src="js/early.js"></script>\n'
        '<script defer src="js/app.js"></script>\n'
        "</head><body style=\"background:url('img/bg.png')\">\n"
        '<img src="img/logo.png" srcset="img/logo.png 1x, img/logo@2x.png 2x" alt="">\n'
        '<svg><use href="img/icons.svg#bell"></use></svg>\n'
        "<p>Hola</p>\n"
        "</body></html>\n"
    ))
    _write(folder / "css" / "app.css", '@import "tokens.css";\n.card { background: url(../img/bg.png); }\n')
    _write(folder / "css" / "tokens.css", (
        '@font-face { font-family: "App"; src: url("../fonts/app.woff2") format("woff2"); }\n'
        ":root { --surface: #111111; }\n"
    ))
    _write(folder / "js" / "early.js", "window.early = 1;\n")
    _write(folder / "js" / "app.js", 'document.body.dataset.ready = "1";\nfetch("data.json");\n')
    _write(folder / "data.json", "{}")
    for name in ("icon.png", "bg.png", "logo.png", "logo@2x.png"):
        _write(folder / "img" / name, PNG)
    _write(folder / "img" / "icons.svg", SPRITE)
    _write(folder / "fonts" / "app.woff2", WOFF2)
    return folder


def test_bundle_inlines_every_local_resource_and_verifies_the_result(tmp_path):
    folder = _local_mockup(tmp_path)
    original = (folder / "index.html").read_bytes()
    report = bundle_mockup(folder / "index.html")
    out = folder / "index.bundle.html"
    assert report["written"] and report["out"] == str(out)
    assert (folder / "index.html").read_bytes() == original
    html = out.read_text(encoding="utf-8")
    gone = ("css/app.css", "js/app.js", "img/logo.png", "img/bg.png", "fonts/app.woff2", "icons.svg", "preconnect")
    assert not [name for name in gone if name in html]
    assert '<style media="screen">' in html and "--surface: #111111" in html
    assert "data:font/woff2;base64," in html and "data:image/png;base64," in html
    assert html.index("window.early") < html.index("</head>")
    assert html.index("<p>Hola</p>") < html.index("document.body.dataset.ready") < html.index("</body>")
    assert 'href="#bell"' in html and 'id="bell"' in html
    assert html.index('id="bell"') < html.index('href="#bell"')
    kinds = sorted(entry["kind"] for entry in report["embedded"])
    assert kinds == [
        "font", "icon", "image", "image", "image", "script", "script", "sprite", "stylesheet", "stylesheet",
    ]
    assert [item["ref"] for item in report["dropped"]] == ["https://fonts.gstatic.com"]
    reasons = {(item["file"], item["line"], item["reason"]) for item in report["warnings"]}
    assert ("js/app.js", 2, "fetch() at runtime, left as is") in reasons
    assert ("js/app.js", 2, "data.json is loaded by a script at runtime, left as is") in reasons
    assert report["left"] == [] and report["verified"] and report["failed"] == []
    assert report["bytes"]["bundle"] > report["bytes"]["html"]


def test_bundle_downloads_remote_fonts_and_skips_subsets_the_text_never_uses(tmp_path, monkeypatch):
    folder = tmp_path / "mock"
    _write(folder / "page.html", (
        '<link href="https://fonts.googleapis.com/css2?family=Inter&display=swap" rel="stylesheet">\n'
        '<p>Configuración</p><img src="https://cdn.example.org/missing.png">\n'
    ))
    google = (
        "/* cyrillic */\n@font-face { font-family: 'Inter'; src: url(https://fonts.gstatic.com/cyr.woff2) "
        "format('woff2'); unicode-range: U+0400-045F; }\n"
        "/* latin */\n@font-face { font-family: 'Inter'; src: url(https://fonts.gstatic.com/lat.woff2) "
        "format('woff2'); unicode-range: U+0000-00FF, U+2000-206F; }\n"
    )
    calls: list[str] = []

    def fake(url, max_bytes):
        calls.append(url)
        if "googleapis" in url:
            return google.encode(), "text/css; charset=utf-8", url
        if url.endswith("lat.woff2"):
            return WOFF2, "font/woff2", url
        raise FetchError("HTTP 404")

    monkeypatch.setattr(bundle, "fetch", fake)
    report = bundle_mockup(folder / "page.html")
    html = (folder / "page.bundle.html").read_text(encoding="utf-8")
    assert "https://fonts.gstatic.com/cyr.woff2" not in calls and report["font_faces_dropped"] == 1
    assert "data:font/woff2;base64," in html and "U+0400" not in html
    assert report["failed"] == [{"ref": "https://cdn.example.org/missing.png", "reason": "HTTP 404"}]
    assert report["left"] == [{"ref": "https://cdn.example.org/missing.png", "in": "<img>"}]
    assert report["verified"]
    off = bundle_mockup(folder / "page.html", out=tmp_path / "off.html", remote=False)
    assert {item["reason"] for item in off["failed"]} == {"remote resources are off"} and off["verified"]


def test_bundle_leaves_module_imports_media_and_frames_as_reported_references(tmp_path):
    folder = tmp_path / "mock"
    _write(folder / "index.html", (
        '<script type="module" src="js/main.js"></script>\n'
        "<video src=\"clip.mp4\" poster=\"img/poster.png\"></video>\n"
        '<iframe src="other.html"></iframe>\n'
        '<script type="module">\nimport { go } from "./js/util.js";\ngo();\n</script>\n'
    ))
    _write(folder / "js" / "main.js", 'import { go } from "./util.js";\ngo();\n')
    _write(folder / "js" / "util.js", "export const go = () => 1;\n")
    _write(folder / "img" / "poster.png", PNG)
    report = bundle_mockup(folder / "index.html")
    html = (folder / "index.bundle.html").read_text(encoding="utf-8")
    assert '<script type="module" src="js/main.js"></script>' in html and "data:image/png" in html
    reasons = [(item["file"], item["line"], item["reason"]) for item in report["warnings"]]
    assert ("js/main.js", 1, "module imports ./util.js, so it stays a reference") in reasons
    assert ("index.html", 5, "module imports ./js/util.js, so it stays a reference") in reasons
    assert ("index.html", 2, "<video> is not bundled") in reasons
    assert ("index.html", 3, "<iframe> is not bundled") in reasons
    assert sorted(item["ref"] for item in report["left"]) == ["clip.mp4", "js/main.js", "other.html"]
    assert report["verified"]


def test_bundle_refuses_files_outside_its_folder_and_files_that_are_not_web_assets(tmp_path):
    _write(tmp_path / "secret.png", PNG)
    folder = tmp_path / "mock"
    _write(folder / "index.html", '<img src="../secret.png"><img src="notes"><link rel="stylesheet" href="x.txt">\n')
    _write(folder / "notes", "not an image at all")
    _write(folder / "x.txt", "body{}")
    report = bundle_mockup(folder / "index.html")
    reasons = {item["ref"]: item["reason"] for item in report["failed"]}
    assert reasons[str((tmp_path / "secret.png").resolve())] == "outside the mockup's folder"
    assert reasons["notes"].startswith("not an image")
    assert reasons["x.txt"].startswith("not a stylesheet")
    assert report["written"] is False and report["out"] is None and report["verified"]
    widened = bundle_mockup(folder / "index.html", out=tmp_path / "wide.html", root=tmp_path)
    assert {"ref": "secret.png", "kind": "image"}.items() <= widened["embedded"][0].items()


def test_bundle_writes_nothing_for_a_self_contained_mockup_and_never_overwrites_it(tmp_path):
    page = tmp_path / "solo.html"
    _write(page, "<style>body{color:#111}</style><img src=\"data:image/png;base64,AAAA\"><a href=\"https://x.org\">x</a>")
    report = bundle_mockup(page)
    assert report["written"] is False and not (tmp_path / "solo.bundle.html").exists()
    assert report["left"] == [] and report["verified"]
    with pytest.raises(ValueError):
        bundle_mockup(page, out=page)


def test_leftovers_and_srcset_parsing():
    html = (
        '<img srcset="a.png 1x, data:image/png;base64,AA== 2x"><a href="b.html">b</a>'
        "<div style=\"background:url('c.png')\"></div><style>@import 'd.css'; /* url(e.png) */</style>"
    )
    assert [item["ref"] for item in leftovers(html)] == ["a.png", "c.png", "d.css"]
    assert bundle._candidates("x.png 1x,y.png  2x , z.png") == [("x.png", "1x"), ("y.png", "2x"), ("z.png", "")]


def test_check_mockup_reads_the_linked_stylesheets_of_a_mockup_file(tmp_path):
    app = tmp_path / "app"
    _write(app / "tokens.css", ":root { --surface: #15181e; --radius-md: 8px; }\n")
    folder = tmp_path / "mock"
    _write(folder / "index.html", '<link rel="stylesheet" href="style.css"><div class="card"></div>\n')
    _write(folder / "style.css", '@import "base.css";\n.card { border-radius: 7px; }\n')
    _write(folder / "base.css", ".card { color: #c084fc; }\n")
    report = check_mockup(str(folder / "index.html"), str(app))
    assert report["findings"]["radius"] == [{"value": 7.0, "count": 1, "closest": 8.0}]
    assert [item["value"] for item in report["findings"]["colors"]] == ["#c084fc"]


def test_fetch_refuses_private_hosts_credentials_and_redirects_to_them(monkeypatch):
    monkeypatch.setattr(fetch, "_public", lambda host: host == "host.example")
    assert fetch.blocked("http://127.0.0.1/x") == "not a public host"
    assert fetch.blocked("https://user:pw@host.example/") == "carries credentials"
    assert fetch.blocked("ftp://host.example/") == "not an http(s) URL"
    assert fetch.blocked("https://host.example/f.css") is None
    with pytest.raises(FetchError, match="not a public host"):
        fetch.fetch("http://10.0.0.1/a.css", 1024)
    assert fetch._Redirects().redirect_request(None, None, 302, "Found", {}, "http://127.0.0.1/admin") is None


def test_fetch_connects_only_to_the_address_it_vetted(monkeypatch):
    private = [(fetch.socket.AF_INET, fetch.socket.SOCK_STREAM, 6, "", ("10.0.0.5", 443))]
    monkeypatch.setattr(fetch.socket, "getaddrinfo", lambda *args, **kwargs: private)
    monkeypatch.setattr(fetch.socket, "socket", lambda *args: pytest.fail("no socket for a private address"))
    with pytest.raises(OSError, match="not a public host"):
        fetch._VettedHTTPS("host.example", 443, context=fetch._SSL).connect()


def test_bundle_writes_nothing_when_only_unused_font_faces_would_go(tmp_path):
    page = tmp_path / "faces.html"
    _write(page, (
        '<style>@font-face { font-family: "A"; src: url("missing/cyr.woff2"); unicode-range: U+0400-045F; }\n'
        '@font-face { font-family: "A"; src: url("missing/lat.woff2"); unicode-range: U+0000-00FF; }</style><p>Hola</p>'
    ))
    report = bundle_mockup(page)
    assert report["written"] is False and report["font_faces_dropped"] == 1
    assert [item["ref"] for item in report["failed"]] == ["missing/lat.woff2"]
    assert report["bytes"]["bundle"] == report["bytes"]["html"] and report["verified"]


def test_bundle_strips_scripts_handlers_and_links_out_of_an_inlined_sprite(tmp_path):
    folder = tmp_path / "mock"
    _write(folder / "index.html", '<svg><use href="icons.svg#bell"/></svg><svg><use href="evil.svg#x"/></svg>\n')
    _write(folder / "icons.svg", (
        '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">'
        '<script>alert(1)</script><foreignObject><div/></foreignObject>'
        '<symbol id="bell" onload="alert(2)" viewBox="0 0 24 24"><a href="javascript:alert(3)"><path d="M1 1h2"/></a>'
        '<use xlink:href="#bell-dot"/></symbol><symbol id="bell-dot"><circle r="1"/></symbol></svg>'
    ))
    _write(folder / "evil.svg", (
        '<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY lol "lol">]>'
        '<svg xmlns="http://www.w3.org/2000/svg"><symbol id="x">&lol;</symbol></svg>'
    ))
    report = bundle_mockup(folder / "index.html")
    html = (folder / "index.bundle.html").read_text(encoding="utf-8")
    for absent in ("<script", "foreignObject", "onload", "javascript:"):
        assert absent not in html
    assert 'id="bell"' in html and 'xlink:href="#bell-dot"' in html and 'href="#bell"' in html
    assert '<path d="M1 1h2" />' in html
    stripped = next(item for item in report["warnings"] if item["file"] == "icons.svg")["reason"]
    assert "<script>" in stripped and "<foreignObject>" in stripped and "onload=" in stripped and "href=" in stripped
    assert {"ref": "evil.svg", "reason": "not a well-formed SVG without a DTD"} in report["failed"]
    assert report["verified"]


def test_locate_follows_the_url_rules_and_never_reaches_a_network_share(tmp_path, monkeypatch):
    folder = tmp_path / "mock"
    _write(folder / "index.html", (
        '<img src="\\\\attacker\\share\\a.png"><img src="file://attacker/share/b.png">'
        '<img src="//attacker/share/c.png"><img src="img\\d.png"><img src="C:/secret.png">\n'
    ))
    _write(folder / "img" / "d.png", PNG)
    resolved: list[str] = []
    original = bundle.Path.resolve

    def watch(self, *args, **kwargs):
        resolved.append(str(self))
        return original(self, *args, **kwargs)

    monkeypatch.setattr(bundle.Path, "resolve", watch)
    monkeypatch.setattr(bundle, "fetch", lambda url, max_bytes: (_ for _ in ()).throw(FetchError("blocked in test")))
    report = bundle_mockup(folder / "index.html")
    reasons = {item["ref"]: item["reason"] for item in report["failed"]}
    assert reasons["https://attacker/share/a.png"] == "blocked in test"
    assert reasons["network:file://attacker/share/b.png"] == "a network path"
    assert reasons["https://attacker/share/c.png"] == "blocked in test"
    assert reasons["unsupported:C:/secret.png"] == "not a local path"
    assert not [path for path in resolved if "attacker" in path]
    assert [entry["ref"] for entry in report["embedded"]] == ["img/d.png"]
