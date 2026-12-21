"""Run one task the sfx server sends as JSON on stdin and answer it as JSON on stdout."""
from __future__ import annotations

import json
import sys
from typing import Any

import soundfile as sf


def write(source: str, target: str, container: str, subtype: str) -> None:
    data, sample_rate = sf.read(source, dtype="float32")
    sf.write(target, data, sample_rate, format=container, subtype=subtype)


def read(source: str, target: str) -> None:
    data, sample_rate = sf.read(source, dtype="float32", always_2d=True)
    sf.write(target, data, sample_rate, format="WAV", subtype="FLOAT")


def run(task: str, args: dict[str, Any]) -> Any:
    if task == "write":
        return write(args["source"], args["target"], args["container"], args["subtype"])
    if task == "read":
        return read(args["source"], args["target"])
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
