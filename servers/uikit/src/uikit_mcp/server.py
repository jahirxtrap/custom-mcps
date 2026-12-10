"""uikit MCP server: interface guidance and contrast measured against the real code."""
from __future__ import annotations

import json

from fastmcp import FastMCP
from tokenkit import (
    bundle_mockup as _bundle_mockup,
    check_contrast as _check_contrast,
    check_mockup as _check_mockup,
    contrast_of as _contrast_of,
    design_guide as _design_guide,
    find_pairs as _find_pairs,
    read_tokens as _read_tokens,
    review_context as _review_context,
)

mcp = FastMCP(
    name="uikit",
    instructions=(
        "Interface design measured, not argued: it reads a theme's design tokens, works out "
        "which colors the code actually puts together, checks them against WCAG, measures a "
        "mockup against the design the app's code really uses, and packs a mockup into one "
        "self-contained file. Framework-agnostic; it reads only, except bundle_mockup, which "
        "writes nothing but the bundled copy.\n"
        "Tools: design_guide, read_tokens, find_pairs, check_contrast, review_context, contrast, "
        "check_mockup, bundle_mockup.\n"
        "Reach for it when building or reviewing a UI, adding a theme, or picking a color. A new "
        "screen, a new panel or a redesign that touches more than one component starts by asking "
        "the user whether to make a mockup, and waits for the answer: a mockup takes time. With a "
        "yes, discover the app's design first (design_guide('mockup')), build with its values, "
        "measure it with check_mockup and, when it loads anything from beside it or from the "
        "network, deliver what bundle_mockup writes; a change to a single control needs no "
        "mockup. Run check_contrast on the token file with the source folder, so the pairs come "
        "from variant maps and real class usage instead of a guessed table; run review_context "
        "for the heuristics that leave a trace in the code, and read design_guide for the rubric "
        "and the thresholds behind the numbers."
    ),
)


@mcp.tool
def design_guide(topic: str = "") -> str:
    """Return the embedded interface guidance, all of it or one topic: heuristics (Nielsen's
    ten) / laws (Fitts, Hick, Miller, Gestalt and the rest, each from its primary source) /
    contrast (what WCAG actually requires and what is exempt) / targets (pointer size, line
    length, line height, reflow, type and spacing scales) / tokens (naming and theming) / mockup
    (ask first, discover the app's design by reading and counting, build with its values, measure
    it with check_mockup, deliver one self-contained file, bundled with bundle_mockup)."""
    return _design_guide(topic)


@mcp.tool
def bundle_mockup(mockup: str, out: str = "", remote: bool = True, max_kb: int = 2048, root: str = "") -> str:
    """Pack a mockup HTML file and everything it loads into one self-contained copy that opens anywhere
    without its folder or a connection, then verify it. Stylesheets with their @import and scripts go
    inline (deferred and async scripts at the end of <body>); images, srcset, favicons and CSS url()
    fonts and backgrounds become data URIs; an SVG sprite used by <use> is copied into the page.
    `remote` downloads CDN and Google Fonts files too, each up to `max_kb`, from public hosts only;
    unused @font-face subsets are dropped first. Local files come only from under `root` (the mockup's
    folder by default) and only as web types. Writes only `<name>.bundle.html` beside the mockup, or
    `out`; never touches the mockup and writes nothing when there is nothing to embed. Returns sizes,
    what was embedded, what failed, warnings with file and line for what cannot be inlined safely
    (module imports, fetch(), import(), workers, files a script names at runtime, frames, media), and
    every reference the bundle still holds, with `verified` true when each one is accounted for."""
    return json.dumps(_bundle_mockup(mockup, out, remote, max_kb, root))


@mcp.tool
def check_mockup(mockup: str, path: str, extra: str = "") -> str:
    """Measure a mockup against the design the app's own code uses: every color, CSS variable, font
    family, length (spacing, size, type, radius, in px), shadow and icon library the mockup uses
    that never appears under `path`, with the closest value the app does use. `mockup` is the HTML
    file's path or the HTML itself; `path` is the app's source folder; `extra` adds folders
    (comma-separated), such as a component library the app styles come from. Reads CSS, Tailwind
    classes on their default scale, Compose dp/sp and the dependency files. It judges nothing and
    does not measure composition."""
    return json.dumps(_check_mockup(mockup, path, extra))


@mcp.tool
def read_tokens(path: str) -> str:
    """Read the design tokens under `path` and report the themes found, their token names and
    their colors normalized to hex. Understands the three shapes a theme ships in: a source
    object (TS/JS/Kotlin with `light: {...}` / `dark: {...}`), a theme JSON (a `colors` map,
    as a pack carries it) and CSS custom properties. Colors may be hex, rgb(), hsl(), oklch()
    or oklab(). `path` is one file or a folder to walk."""
    return json.dumps(_read_tokens(path))


@mcp.tool
def find_pairs(path: str, src: str = "", prefix: str = "") -> str:
    """Report which foreground/background token pairs are really in play, and how each was
    found: declared by the naming (an `on-x` token sits on `x`), tied together by a variant
    map (the variant that styles a surface and the one that styles its text), or simply used
    in the same class attribute. `src` is the source folder to read; `prefix` strips a token
    prefix such as `app` so `bg-app-surface` resolves to the token `surface`."""
    tokens = _read_tokens(path)["themes"]
    colors = next(iter(tokens.values()), {})
    return json.dumps(_find_pairs(colors, src or None, prefix))


@mcp.tool
def check_contrast(path: str, src: str = "", prefix: str = "", include_decorative: bool = False) -> str:
    """Measure every pair of every theme under `path` against WCAG 2.2: 4.5:1 for text, 3:1
    for large text and for anything that reads as a border or outline. Pass `src` (the source
    folder) so the pairs come from the code rather than a table, and `prefix` for a token
    prefix like `app`. A translucent color is composited onto what sits behind it before
    measuring. Decorative tokens (logo, shadow, scrollbar, hover) are skipped unless
    `include_decorative`. Returns the failures first, each with its ratio and where it is used."""
    return json.dumps(_check_contrast(path, src or None, prefix, include_decorative))


@mcp.tool
def review_context(path: str) -> str:
    """Gather the evidence a usability review needs, for the four heuristics that leave a trace
    in the code: an action with no loading state (visibility of system status), a destructive
    call with no confirmation nearby (error prevention), an exception rendered as it came
    (helping the user recover), and user-facing text outside i18n (speaking the user's
    language). It reports places to look, never verdicts, and clears a line when the file holds
    the missing piece elsewhere. Walk the hits with design_guide('heuristics') as the rubric;
    the other six heuristics are read, not measured."""
    return json.dumps(_review_context(path))


@mcp.tool
def contrast(front: str, back: str) -> str:
    """Contrast ratio between two colors given directly, in any CSS notation (#hex, rgb(),
    hsl(), oklch(), oklab()), with the AA and AAA verdicts. For a quick check while picking a
    color; use check_contrast to audit a whole theme."""
    return json.dumps(_contrast_of(front, back))


def main() -> None:
    mcp.run()
