from __future__ import annotations

import pytest
from conftest import RUST_SERVERS


@pytest.mark.parametrize("name", RUST_SERVERS)
def test_every_rust_server_names_its_tools_in_its_instructions(rust_server, name):
    server = rust_server(name)
    text = server.info()["instructions"]
    assert "Tools:" in text and len(text.splitlines()) >= 3
    listed = text.split("Tools:", 1)[1]
    assert not {tool for tool in server.tools() if tool not in listed}
