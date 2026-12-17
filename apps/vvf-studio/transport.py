"""Finite HTTPS transport; no redirects, credentials, live streaming or auto-retry."""
from __future__ import annotations
import hashlib
import http.client
import ipaddress
import socket
import ssl
import time
from urllib.parse import urlsplit

MAX_TRANSFER_BYTES = 2 * 1024**3
TIMEOUT = 15
DEADLINE = 300
CHUNK = 256*1024


class TransportError(ValueError):
    pass


def validate_url(url):
    if not isinstance(url, str) or len(url) > 4096 or any(ord(c) <= 32 or ord(c) >= 127 for c in url):
        raise TransportError("invalid URL")
    try:
        u = urlsplit(url)
        port = u.port or 443
    except ValueError as e:
        raise TransportError("invalid URL authority") from e
    if (u.scheme != "https" or not u.hostname or u.username is not None or u.password is not None
            or u.fragment or u.query or "%" in u.hostname or "\\" in u.netloc or not 1 <= port <= 65535):
        raise TransportError("only explicit HTTPS URLs without credentials, query or fragment are supported")
    return u.hostname, port, u.path or "/"


def verified_address(host, port, explicit_local_ip=None):
    allowed = ipaddress.ip_address(explicit_local_ip) if explicit_local_ip else None
    records = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
    if not records:
        raise TransportError("no destination addresses")
    addresses = [ipaddress.ip_address(record[4][0]) for record in records]
    # Reject mixed permitted/forbidden results rather than silently selecting one.
    if any(not a.is_global and a != allowed for a in addresses):
        raise TransportError("destination IP is non-public; explicit exact local IP policy required")
    return str(addresses[0])


class PinnedHTTPS(http.client.HTTPSConnection):
    def __init__(self, host, port, address, context):
        super().__init__(host, port, timeout=TIMEOUT, context=context)
        self.address = address

    def connect(self):
        # Pin vetted resolution for this connection; TLS validates original hostname.
        raw = socket.create_connection((self.address, self.port), self.timeout)
        try:
            self.sock = self._context.wrap_socket(raw, server_hostname=self.host)
        except BaseException:
            raw.close()
            raise


def connection(url, explicit_local_ip=None, cafile=None):
    host, port, path = validate_url(url)
    address = verified_address(host, port, explicit_local_ip)
    context = ssl.create_default_context(cafile=cafile)
    return PinnedHTTPS(host, port, address, context), path


def get(url, dest, *, explicit_local_ip=None, cafile=None, cap=MAX_TRANSFER_BYTES):
    conn,path = connection(url,explicit_local_ip,cafile)
    total = 0
    deadline = time.monotonic()+DEADLINE
    try:
        conn.request("GET",path,headers={"Accept-Encoding":"identity"})
        response = conn.getresponse()
        if response.status != 200:
            raise TransportError(f"HTTP source refused ({response.status}); redirects not followed")
        if response.getheader("Content-Encoding", "identity").lower() != "identity":
            raise TransportError("encoded transfer not supported")
        length = response.getheader("Content-Length")
        if length is not None and (not length.isdecimal() or int(length)>cap):
            raise TransportError("source length exceeds policy or is malformed")
        while True:
            if time.monotonic()>deadline:
                raise TransportError("source deadline exceeded")
            block=response.read(CHUNK)
            if not block:
                break
            total += len(block)
            if total > cap:
                raise TransportError("source exceeded byte cap")
            dest.write(block)
        if length is not None and total != int(length):
            raise TransportError("source truncated")
        return total
    finally:
        conn.close()


def put(url, source, *, expected_sha256, explicit_local_ip=None, cafile=None):
    """Caller must explicitly authorize destination and verified local artifact."""
    conn,path = connection(url,explicit_local_ip,cafile)
    deadline=time.monotonic()+DEADLINE
    try:
        with open(source,"rb") as f:
            import os
            size=os.fstat(f.fileno()).st_size
            if not 0 < size <= MAX_TRANSFER_BYTES:
                raise TransportError("invalid upload length")
            # Open file only once; verify identity before sending and hash transmitted bytes.
            sha=hashlib.sha256()
            while block:=f.read(CHUNK):
                sha.update(block)
            if sha.hexdigest()!=expected_sha256:
                raise TransportError("verified artifact identity changed")
            f.seek(0)
            conn.putrequest("PUT",path,skip_accept_encoding=True)
            conn.putheader("Content-Type","application/octet-stream")
            conn.putheader("Content-Length",str(size))
            conn.endheaders()
            sent=hashlib.sha256()
            remaining=size
            while remaining:
                if time.monotonic()>deadline:
                    raise TransportError("delivery deadline exceeded; remote state may be partial")
                block=f.read(min(CHUNK,remaining))
                if not block:
                    raise TransportError("artifact truncated; remote state may be partial")
                conn.send(block)
                sent.update(block)
                remaining-=len(block)
            if sent.hexdigest()!=expected_sha256:
                raise TransportError("artifact changed while sending; remote state may be partial")
        response=conn.getresponse()
        if response.status not in (200,201,204):
            raise TransportError(f"upload not confirmed ({response.status}); remote state may be partial")
        # A successful HTTP status does not prove remote bytes match.
        return {"http_status":response.status,"bytes_sent":size,
                "sent_sha256":sent.hexdigest(),"remote_integrity":"not independently confirmed"}
    finally:
        conn.close()
