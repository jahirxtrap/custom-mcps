# pixelart MCP server

A standalone MCP server for **drawing, inspecting and verifying pixel art by data**.
Engine-agnostic (works for 8×8, 16×16, 32×32, 64×64) — it knows nothing about any
project, engine or game. The pixel-art principles are embedded, so it is self-contained;
for reference-driven design and sprite animation it points to the complementary
[pixel-art-sprites](https://github.com/omer-metin/skills-for-antigravity) skill.

Written in Rust on [`rmcp`](https://docs.rs/rmcp) and the [`image`](https://docs.rs/image) crate: one
binary, ready in about 0.01 s. It draws what the Python server drew pixel for pixel: the same ramps
and rounding, the same shading, and Pillow's own alpha compositing for the checkerboard preview.

## Tools

| Tool | Purpose |
|---|---|
| `pixel_guide` | Embedded pixel-art principles, tuned to a sprite size (color budget, outline gotchas, ramps). |
| `search_reference` | Build a reference brief before drawing: web-search queries (photos + similar pixel arts), what to extract, how to translate to pixels. Optional. |
| `render_sprite` | Render a sprite from a declarative JSON spec (silhouette → shade → outline → symmetry). Returns the upscaled preview + a `path=` line. |
| `from_grid` | Build a PNG from an explicit 2D matrix (hex cells, or symbols + a palette map). |
| `to_grid` | Dump a PNG as a 2D matrix (`hex` or `index` format) to read a reference or edit pixels. |
| `patch` | Edit an existing PNG by rows: `[[x, y, "cells"], ...]` where `.` clears, a space keeps and any other symbol is a palette key (by default the keys `to_grid` reports). Writes to `out` or a temp file and returns the before/after preview with the changed count. |
| `preview` | Upscale PNG(s) with NEAREST on a checkerboard (never blurs) for inspection; `folder` adds every PNG under it and lists each sprite's size, content box and colors. |
| `compare` | Before and after sheets: paired PNGs upscaled in two rows, then each pair at 1x, with sizes, content boxes and the pixels that changed. |
| `animate` | Frames played as an animated GIF on the checkerboard, at the fps given, to check a walk cycle or an effect. |
| `palette` | Extract + count + budget-check a PNG's colors, or generate a ramp from a base color. |
| `check` | Validate a PNG: anti-aliasing, canvas-edge contact, floating pixels, color budget. |

## The `render_sprite` spec

```json
{
  "size": 16,
  "layers": [
    {
      "shape": { "rows": ["....####....", "..."] },
      "fill": { "ramp": { "base": "#8a5a33", "kind": "art" },
                "shade": { "ambient": 0.42, "top": 0.40, "left": 0.24 } }
    }
  ],
  "outline": "#221710",
  "symmetry": false,
  "out": "sprite.png"
}
```

- `shape`: `{rows:[...]}` (ASCII, `.`=empty) · `{rect:[x0,y0,x1,y1]}` · `{disc:[cx,cy,r]}` ·
  `{pixels:[[x,y]...]}` · or a **list** of those (union).
- `fill`: `{color:"#rrggbb"}` (flat) · or `{ramp:{base,kind,steps}, shade:{...}}` where shade is
  `{ambient,top,left}` (directional) or `{sphere:{cx,cy,r}}` (lit sphere).
- `outline`: hex color drawn last, or omit for none.
- `symmetry`: mirror the left half onto the right before outlining.

## Output contract (UI-agnostic)

`render_sprite` and `preview` return a standard image block **and** a text line
`path=<abs> mime=image/png size=NxN ...`. The server never targets a specific UI —
showing the image is the host agent's job (e.g. a client that renders markdown images).

## Integrations

- **image** — reads PNG, JPEG, GIF, WebP, BMP, TIFF, TGA, ICO and PNM references, writes the PNGs.
- **pixel-art-sprites skill** (complementary, not required): reference-driven design, sprite-sheet
  animation, Aseprite workflows. Install with this server's own setup
  `uv run python servers/pixelart/setup.py`, or directly:
  `npx skills add https://github.com/omer-metin/skills-for-antigravity --skill pixel-art-sprites`.
- **Optional, future**: an Aseprite-CLI importer, enabled only if `aseprite` is on PATH.

## Install as a Claude Code plugin

```
/plugin install pixelart --marketplace jahirxtrap/custom-mcps
```

The plugin needs [uv](https://docs.astral.sh/uv/), which runs `launch.py`: on the first start of each
version it downloads the binary for your system (Windows, macOS or Linux, x86_64 or ARM64) from this
repository's GitHub release `pixelart-<version>`, checks it against the release's `SHA256SUMS`, keeps
it in the plugin's `bin/` folder and starts it; later starts run the kept binary. It stays on that
version until you update the plugin.

Build it from a checkout with `cargo build --release -p pixelart-mcp` (the binary lands in
`target/release`); `scripts/register.py` registers that binary for any MCP client, see the
[root README](../../README.md#use-it-from-claude-code).
