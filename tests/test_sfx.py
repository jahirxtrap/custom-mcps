from __future__ import annotations

import json
import os
import re
from pathlib import Path

import pytest
import soundfile as sf
from PIL import Image

TOOLS = ["encode", "inspect", "sfx_guide", "synth_bank", "synth_sfx", "waveform"]
SUMMARY = re.compile(r"path=(.+) mime=(\S+) duration=(\S+)s peak=(\S+) lufs=(\S+) sr=(\d+) waveform=(.+)")
TONE = {"type": "osc", "wave": "sine", "freq": 440, "env": {"shape": "decay", "power": 2}}


@pytest.fixture(scope="module")
def sfx(rust_server):
    return rust_server("sfx")


def _without_ffmpeg(sfx):
    program = "ffmpeg.exe" if os.name == "nt" else "ffmpeg"
    folders = [folder for folder in os.environ["PATH"].split(os.pathsep) if not (Path(folder) / program).exists()]
    return sfx.with_env(PATH=os.pathsep.join(folders), FFMPEG="")


def _synth(sfx, tmp_path, spec, name="effect.wav", **args):
    out = tmp_path / name
    result = sfx.result("synth_sfx", spec=json.dumps({**spec, "out": str(out)}), out_dir=str(tmp_path), **args)
    assert not result.is_error, result.content[0].text
    image, line = result.content[:2]
    found = SUMMARY.fullmatch(line.text)
    assert image.type == "image" and found and found.group(1) == str(out)
    return out, found


def test_sfx_registers_its_tools(sfx):
    assert sfx.tools() == TOOLS


def test_guide_mentions_ffmpeg(sfx):
    assert "ffmpeg" in sfx.call("sfx_guide").lower()


def test_synth_normalizes_and_reports_the_written_file(sfx, tmp_path):
    out, found = _synth(sfx, tmp_path, {"duration": 0.2, "format": "wav", "layers": [TONE]})
    assert found.group(2, 3, 4, 6) == ("audio/wav", "0.2", "0.9", "44100")
    assert Image.open(found.group(7)).size == (640, 200)
    report = sfx.call("inspect", path=str(out))
    assert {key: report[key] for key in ("duration", "sample_rate", "peak", "rms", "clipping_samples")} == {
        "duration": 0.2, "sample_rate": 44100, "peak": 0.9, "rms": 0.2862, "clipping_samples": 0,
    }
    assert report["lufs"] == float(found.group(5)) and report["drone_hz"] is None
    assert report["notes"] == ["tonal: a clear pitch"]


def test_loudness_targets_loops_scatter_and_banks(sfx, tmp_path):
    drop = {"type": "osc", "freq": 1400, "env": {"shape": "decay", "power": 8},
            "scatter": {"every": 1.0, "length": 0.2, "pitch": 0.2, "gain": [0.3, 0.8], "seed": 5}}
    bed = {"duration": 6, "loop": True, "normalize": {"lufs": -30}, "format": "wav",
           "layers": [{"type": "noise", "filter": 0.97, "seed": 3}, drop]}
    hum = {"duration": 3, "format": "wav", "layers": [{"type": "osc", "freq": 110}]}
    hit = {"duration": 0.25, "variants": 3, "pitch": 0.1, "format": "wav", "layers": [TONE]}
    specs = json.dumps({"bed": bed, "hum": hum, "hit": hit})
    bank = sfx.call("synth_bank", out_dir=str(tmp_path / "bank"), specs=specs)
    sounds = {sound["name"]: sound for sound in bank["sounds"]}
    assert sorted(sounds) == ["bed", "hit_1", "hit_2", "hit_3", "hum"] and bank["count"] == 5
    assert abs(sounds["bed"]["lufs"] + 30) <= 0.2 and "noise-like: no clear pitch" in sounds["bed"]["notes"]
    assert any("drone" in note for note in sounds["hum"]["notes"])
    data, rate = sf.read(sounds["bed"]["path"])
    assert len(data) == 6 * rate and abs(data[-1] - data[0]) < 0.05
    takes = [sf.read(sounds[f"hit_{index}"]["path"])[0] for index in (1, 2, 3)]
    assert not (takes[0] == takes[1]).all()
    bad = sfx.result("synth_bank", out_dir=str(tmp_path / "bank"), specs=json.dumps({"../x": hum}))
    assert bad.is_error and "not a plain file name" in bad.content[0].text


def test_normalize_can_be_disabled(sfx, tmp_path):
    out, found = _synth(sfx, tmp_path, {"duration": 0.05, "normalize": 0, "format": "wav",
                                        "layers": [{"type": "osc", "freq": 440, "gain": 0.3}]})
    assert float(found.group(4)) < 0.5


def test_layers_mix_into_one_channel_or_several(sfx, tmp_path):
    spec = {"duration": 0.15, "format": "wav", "channels": 2, "sample_rate": 22050,
            "layers": [{"type": "pluck", "freq": 330, "gain": 0.8}, {"type": "ring", "a": 440, "b": 123, "gain": 0.4}]}
    out, _ = _synth(sfx, tmp_path, spec)
    info = sf.info(str(out))
    assert (info.channels, info.samplerate, info.frames) == (2, 22050, round(0.15 * 22050))


def test_bad_specs_are_reported(sfx):
    assert "unknown layer type: bogus" in sfx.call("synth_sfx", spec=json.dumps({"layers": [{"type": "bogus"}]}))
    assert "unknown wave: pulse" in sfx.call("synth_sfx", spec=json.dumps({"layers": [{**TONE, "wave": "pulse"}]}))
    assert sfx.result("synth_sfx", spec="not json").is_error


def test_waveform_draws_any_audio_file(sfx, tmp_path):
    out, _ = _synth(sfx, tmp_path, {"duration": 0.1, "format": "wav", "layers": [TONE]})
    result = sfx.result("waveform", path=str(out), out_dir=str(tmp_path))
    image, line = result.content
    found = re.fullmatch(r"path=(.+) mime=image/png size=640x200", line.text)
    assert image.type == "image" and found and Image.open(found.group(1)).size == (640, 200)


def test_encode_converts_beside_the_source(sfx, tmp_path):
    out, _ = _synth(sfx, tmp_path, {"duration": 0.1, "format": "wav", "layers": [TONE]})
    answer = sfx.call("encode", path=str(out), fmt="flac", encoder="soundfile")
    assert answer == {"path": str(out.with_suffix(".flac")), "format": "flac"}
    assert sf.info(answer["path"]).format == "FLAC"
    assert "soundfile cannot write 'mp3'" in sfx.call("encode", path=str(out), fmt="mp3", encoder="soundfile")


def test_compressed_audio_goes_through_the_python_part_without_ffmpeg(sfx, tmp_path):
    bare = _without_ffmpeg(sfx)
    out, found = _synth(bare, tmp_path, {"duration": 0.2, "layers": [TONE]}, name="effect.ogg")
    assert found.group(2, 3, 6) == ("audio/ogg", "0.2", "44100")
    assert sf.info(str(out)).format == "OGG"
    assert "use ogg/opus/wav/flac, or install ffmpeg" in bare.call(
        "synth_sfx", spec=json.dumps({"format": "mp3", "layers": [TONE]}))
