# buildkit

An MCP server for **designing low-poly 3D structures by data** — buildings, houses, walls, trees,
props. It is the 3D counterpart of `pixelart`: it carries the **design principles**, gathers
**references**, lets you **define** a structure by spec, **previews** it (isometric + silhouette), and
**checks** it — then emits a **Godot-ready def**. Free and self-contained (no GPU, no paid services).
It does **not** sculpt detailed/organic art and does not do a final render — that is the engine's job.

Written in Rust on [`rmcp`](https://docs.rs/rmcp) and the [`image`](https://docs.rs/image) crate: one
binary, ready in about 0.01 s. It draws what the Python server drew pixel for pixel: the same camera,
the same z-buffered fan of triangles, and dot products fused the way numpy's OpenBLAS does them.

It fits Vorenth's actual pipeline: `house_builder.gd` already builds houses from a `def` dictionary
(`size`, `height`, `roof_height`, `wall_color`, `door`) using boxes + a `SurfaceTool` roof. buildkit
designs and previews that spec, and `godot_def` emits it in the same shape.

## Tools

| Tool | Args | What it does |
|---|---|---|
| `design_guide` | `topic=""` | Low-poly 3D principles: method (blockout first) / silhouette / proportion / composition / color / light / consistency / subjects. |
| `search_reference` | `subject`, `kind=""` | Reference brief: queries (photos, low-poly, plans/elevations), what to extract, how to translate. Doesn't fetch. |
| `render_preview` | `spec`, `view="iso"`, `out_dir=""` | Blockout preview of the spec to a PNG (returns the image + `path=`). `view=iso` or `silhouette`. |
| `check` | `spec` | Proportion/scale, door fit, footprint ratio, palette size, silhouette reminder. |
| `godot_def` | `spec` | A `house_builder`-style def for buildings, or a generic primitives def + a GDScript `FormBuilder`. |

## The spec

```jsonc
// building
{ "type": "building", "footprint": [6, 5], "storeys": 2, "storey_height": 3.0,
  "roof": { "type": "gable|hip|flat|pyramid", "height": 1.6, "overhang": 0.5 },
  "openings": { "door": { "side": "south", "width": 1.8, "height": 2.2 },
                "windows": { "grid": [3, 1], "size": [1.0, 1.2], "sill": 0.9 } },
  "palette": { "wall": "#b8a884", "roof": "#7a3b2a", "door": "#5a3b2a" } }
// tree
{ "type": "tree", "trunk": { "height": 2.5, "radius": 0.25 },
  "foliage": [ { "shape": "cone", "radius": 1.4, "height": 2.0, "y": 2.5 } ],
  "palette": { "trunk": "#5a3b2a", "leaves": "#3a6b3a" } }
// group (explicit primitives)
{ "type": "group", "parts": [
  { "box": [1, 2, 1], "at": [0, 1, 0], "color": "#888", "rotate": 30 },
  { "round": { "radius": [1.2, 0.8], "height": 1.4, "sides": 7, "taper": 0 }, "at": [0, 0, 0] },
  { "ball": { "radius": [0.6, 0.4, 0.6], "sides": 7, "rings": 4 }, "at": [1, 0.6, 1], "mirror": ["x", "z"] },
  { "round": { "radius": 0.25, "height": 2.6 }, "at": [2.4, 0, 0], "radial": { "count": 8 } },
  { "box": [0.5, 0.5, 0.5], "at": [-2, 0.25, -2], "repeat": { "count": 3, "step": [2, 0, 0] } } ] }
```

A group part is a `box` (centered on `at`), a `prism`, a `tri`, a `round` (column, cone with `taper: 0`
or oval, with as many `sides` as wanted) or a `ball` (faceted sphere or ellipsoid). Any part turns with
`rotate` (a yaw or `[x, y, z]` degrees around `at`) and copies itself with `repeat`, `radial` (around
the Y axis) and `mirror` (through the group origin), in that order: symmetric builds come from data,
not from placing every copy by hand.

## The loop (same as pixelart)

`search_reference` (gather) -> `design_guide` (principles) -> spec defines forms/sizes/positions ->
`render_preview` (iso + silhouette to verify) -> `check` -> `godot_def` (into Godot).

## Output contract

`render_preview` returns a standard image block plus a `path=<abs> mime=image/png size=NxN view=...`
line. The server stays UI-agnostic; showing the image is the host agent's job.

## Install as a Claude Code plugin

```
/plugin install buildkit --marketplace jahirxtrap/custom-mcps
```

The plugin needs [uv](https://docs.astral.sh/uv/), which runs `launch.py`: on the first start of each
version it downloads the binary for your system (Windows, macOS or Linux, x86_64 or ARM64) from this
repository's GitHub release `buildkit-<version>`, checks it against the release's `SHA256SUMS`, keeps
it in the plugin's `bin/` folder and starts it; later starts run the kept binary. It stays on that
version until you update the plugin.

Build it from a checkout with `cargo build --release -p buildkit-mcp` (the binary lands in
`target/release`); `scripts/register.py` registers that binary for any MCP client, see the
[root README](../../README.md#use-it-from-claude-code).
