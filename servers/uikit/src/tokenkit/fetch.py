"""Public web resources downloaded with every address vetted at connect time and a size cap."""
from __future__ import annotations

import http.client
import ipaddress
import re
import socket
import ssl
import urllib.error
import urllib.parse
import urllib.request

_USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36"
)
_SAFE = ":/?#[]@!$&'()*+,;=%~"
_SCHEMES = {"http", "https"}
_HOST = re.compile(r"^[A-Za-z0-9.\-]+$|^[0-9A-Fa-f:.]+$")
_TIMEOUT = 20
_SSL = ssl.create_default_context()


class FetchError(Exception):
    """Why a remote resource could not be downloaded."""


def _global(sockaddr: tuple) -> bool:
    return ipaddress.ip_address(sockaddr[0].split("%")[0]).is_global


def _public(host: str) -> bool:
    try:
        infos = socket.getaddrinfo(host, None)
    except socket.gaierror:
        return True
    return all(_global(info[4]) for info in infos)


def blocked(url: str) -> str | None:
    """Why a URL is never opened: a non-http(s) scheme, credentials in it, or a non-public host."""
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme not in _SCHEMES:
        return "not an http(s) URL"
    if parsed.username or parsed.password:
        return "carries credentials"
    host = parsed.hostname or ""
    if not host or not _HOST.match(host):
        return "no valid host"
    if not _public(host):
        return "not a public host"
    return None


class _Vetted:
    """A connection that resolves once, refuses any non-public address and connects to the vetted one."""

    def connect(self) -> None:
        infos = socket.getaddrinfo(self.host, self.port, type=socket.SOCK_STREAM)
        if not infos:
            raise OSError("dns")
        if not all(_global(info[4]) for info in infos):
            raise OSError("not a public host")
        family, kind, proto, _, sockaddr = infos[0]
        sock = socket.socket(family, kind, proto)
        sock.settimeout(self.timeout)
        sock.connect(sockaddr)
        self.sock = sock


class _VettedHTTP(_Vetted, http.client.HTTPConnection):
    pass


class _VettedHTTPS(_Vetted, http.client.HTTPSConnection):
    def connect(self) -> None:
        super().connect()
        self.sock = self._context.wrap_socket(self.sock, server_hostname=self.host)


class _HTTPHandler(urllib.request.HTTPHandler):
    def http_open(self, req):
        return self.do_open(_VettedHTTP, req)


class _HTTPSHandler(urllib.request.HTTPSHandler):
    def https_open(self, req):
        return self.do_open(_VettedHTTPS, req, context=self._context)


class _Redirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if blocked(newurl):
            return None
        return super().redirect_request(req, fp, code, msg, headers, newurl)


_OPENER = urllib.request.build_opener(_Redirects(), _HTTPHandler(), _HTTPSHandler(context=_SSL))


def _reason(error: object) -> str:
    if isinstance(error, (socket.timeout, TimeoutError)) or "timed out" in str(error):
        return "timeout"
    if isinstance(error, socket.gaierror):
        return "dns"
    if isinstance(error, ConnectionRefusedError):
        return "connection refused"
    return str(error)[:80]


def fetch(url: str, max_bytes: int) -> tuple[bytes, str, str]:
    """The body, the served content type and the final URL of a public resource no larger than max_bytes."""
    reason = blocked(url)
    if reason:
        raise FetchError(reason)
    request = urllib.request.Request(
        urllib.parse.quote(url, safe=_SAFE), headers={"User-Agent": _USER_AGENT, "Accept": "*/*"}
    )
    try:
        with _OPENER.open(request, timeout=_TIMEOUT) as response:
            data = response.read(max_bytes + 1)
            if len(data) > max_bytes:
                raise FetchError(f"over the {max_bytes // 1024} KB cap")
            return data, response.headers.get("Content-Type", ""), response.geturl()
    except urllib.error.HTTPError as error:
        raise FetchError(f"HTTP {error.code}") from error
    except urllib.error.URLError as error:
        raise FetchError(_reason(error.reason)) from error
    except (OSError, ValueError) as error:
        raise FetchError(_reason(error)) from error
