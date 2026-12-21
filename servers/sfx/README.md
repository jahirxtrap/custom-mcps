# sfx MCP server

A standalone MCP server for **synthesizing sound effects by data**. Engine-agnostic — it
makes `.ogg` (or wav/opus/flac/mp3) effects of any kind: pickups, UI clicks, lasers,
explosions, jumps, power-ups, magic, impacts, whooshes. It knows nothing about any
project, engine or game. The SFX-design principles are embedded, so it needs no external
skill.

Written in Rust on [`rmcp`](https://docs.rs/rmcp): one binary synthesizes, writes WAV, reads WAV,
draws the waveform and measures the file, ready in about 0.01 s. It produces what the Python server
produced sample for sample: the same oscillators, envelopes and filters, numpy's own random
generator (PCG64) for noise and plucks, and libsndfile's own float-to-16-bit conversion. Compressed
formats are encoded by ffmpeg when it is on PATH and decoded by libsndfile, as before, in a short
Python process the binary starts (`worker/sfxworker`, soundfile on the pinned `constraints.txt`);
that process also encodes them when ffmpeg is missing, and ffmpeg decodes what libsndfile cannot.

## Tools

| Tool | Purpose |
|---|---|
| `sfx_guide` | Embedded SFX-design guidance: anatomy (transient/body/tail), techniques by intent, rules. |
| `synth_sfx` | Synthesize an effect from a declarative JSON spec. Returns the waveform preview + a `path=` line. |
| `waveform` | Render any audio file's waveform as an image for inspection. |
| `encode` | Convert between formats (wav ↔ ogg/opus/flac/mp3) with the best encoder available. |
| `inspect` | Duration, sample rate, peak, RMS, clipping, lead silence of an audio file. |

## The `synth_sfx` spec

```json
{
  "duration": 0.3,
  "normalize": 0.9,
  "format": "ogg",
  "sample_rate": 44100,
  "channels": 1,
  "quality": 5,
  "layers": [
    { "type": "sweep", "wave": "square", "f0": 600, "f1": 1200,
      "env": { "shape": "ar", "attack": 0.01, "release": 0.28 }, "gain": 0.8 },
    { "type": "osc", "wave": "sine", "freq": 880,
      "env": { "shape": "decay", "power": 3 }, "gain": 0.5, "bitcrush": 6 }
  ],
  "out": "powerup.ogg"
}
```

- `layer.type`: `osc` (wave+freq) · `sweep` (wave+f0+f1) · `noise` (filter 0–1, seed) · `fm` (carrier+mod+index) ·
  `ring` (a+b) · `pluck` (freq, pluck_decay, seed).
- `wave`: `sine` · `square` · `saw` · `triangle`.
- `env.shape`: `decay` (`pow(1-t,power)`) · `hump` (`pow(sin(pi*t),power)`) · `ar` (attack+release) · `adsr`.
- Per layer: `gain`, plus optional shaping `lowpass` / `highpass` / `bitcrush` / `drive`.
- **Output settings are optional** — defaults: peak `0.9`, `ogg`, `44100` Hz, mono, quality `~5`.

The same spec covers any intent: coin (ascending sine sweep), laser (descending saw + noise),
explosion (noise + long envelope + low-pass), jump (ascending sweep), UI click (very short transient).

## Output contract (UI-agnostic)

`synth_sfx` and `waveform` return a standard image block (the waveform — I can't hear, I verify
by looking) **and** a text line `path=<abs> mime=... duration=... peak=...`. Showing the image or
playing the audio is the host agent's job.

## Encoder

`encoder="auto"` (default) prefers **ffmpeg** when on PATH (quality, more formats) and falls
back to **soundfile**/libsndfile (Ogg/Vorbis, Opus, WAV, FLAC) in the Python part. Force `ffmpeg`
or `soundfile`. WAV is always written and read by the binary itself.

ffmpeg is **optional** — install it only to widen format/codec coverage:
`winget install Gyan.FFmpeg` | `brew install ffmpeg` | `apt install ffmpeg`, or run this server's
own setup `uv run python servers/sfx/setup.py`. `sfx_guide` repeats this under "Tools (optional)".

The Rust sources are in [`src`](src) and the Python part in [`worker/sfxworker`](worker/sfxworker).

## Install as a Claude Code plugin

```
/plugin install sfx --marketplace jahirxtrap/custom-mcps
```

The plugin needs [uv](https://docs.astral.sh/uv/), which runs `launch.py`: on the first start of each
version it downloads the binary for your system (Windows, macOS or Linux, x86_64 or ARM64) from this
repository's GitHub release `sfx-<version>`, checks it against the release's `SHA256SUMS`, keeps it
in the plugin's `bin/` folder and starts it; later starts run the kept binary. Its `PLUGIN_ROOT`
setting tells the binary where the Python part lives. It stays on that version until you update the
plugin.

Build it from a checkout with `cargo build --release -p sfx-mcp` (the binary lands in
`target/release`); `scripts/register.py` registers that binary with `PLUGIN_ROOT` pointing at this
folder, see the [root README](../../README.md#use-it-from-claude-code).
