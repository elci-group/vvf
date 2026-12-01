"""Real LAN discovery, pairing, QUIC/TCP encode/decode and revocation smoke."""
import hashlib
import json
import pathlib
import socket
import struct
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
DAEMON, CTL = ROOT / "bin/vvfd", ROOT / "bin/vvfctl"

def command(*args, ok=True):
    p = subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=45)
    if ok and p.returncode:
        raise RuntimeError(p.stderr)
    return p

def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]

def stop(proc):
    if proc.poll() is None:
        proc.terminate()
    try:
        proc.communicate(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.communicate()

with tempfile.TemporaryDirectory(prefix="vvf-network-") as tmp:
    tmp = pathlib.Path(tmp)
    worker, client, stranger = (tmp / n for n in ["worker", "client", "stranger"])
    for state in [worker, client, stranger]:
        command(CTL, "init", "--state", state)
    cert = (worker / "cert.der").read_bytes()
    worker_id = hashlib.sha256(cert).hexdigest()
    client_id = hashlib.sha256((client / "cert.der").read_bytes()).hexdigest()
    command(DAEMON, "init", "--state", worker)
    assert cert == (worker / "cert.der").read_bytes()
    # Temporary enrollment endpoint, authenticated by the operator-compared pin.
    pairing_port = port()
    pairing = subprocess.Popen([str(DAEMON), "pair-offer", "--state", str(worker), "--listen", f"127.0.0.1:{pairing_port}"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        offer = dict(pairing.stdout.readline().strip().split("=", 1) for _ in range(3))
        time.sleep(0.2)
        assert offer["node_id"] == worker_id
        command(CTL, "pair", "--state", client, "--peer", f"127.0.0.1:{pairing_port}", "--fingerprint", worker_id, "--code", offer["pairing_code"])
        pairing.communicate(timeout=10)
        assert pairing.returncode == 0
    finally:
        stop(pairing)
    command(CTL, "trust", "--state", stranger, "--cert", worker / "cert.der")
    network_port = port()
    def start(transport):
        proc = subprocess.Popen([str(DAEMON), "serve", "--state", str(worker), "--lan", "--listen", f"0.0.0.0:{network_port}", "--transport", transport], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        for _ in range(3):
            if "listen=" in proc.stdout.readline():
                break
        else:
            raise RuntimeError("daemon never reported readiness")
        time.sleep(0.1)
        return proc
    def call(state, operation, transport="auto", *args, auto=False, ok=True):
        return command(CTL, operation, "--state", state, "--peer", "auto" if auto else f"127.0.0.1:{network_port}", "--transport", transport, *args, ok=ok)
    proc = start("auto")
    try:
        assert call(stranger, "capabilities", "quic", ok=False).returncode != 0
        for mode in ["quic", "tcp", "auto"]:
            assert "encode-brick" in call(client, "capabilities", mode).stdout
        assert worker_id in command(CTL, "discover").stdout
        assert "encode-brick" in call(client, "capabilities", auto=True).stdout
        source, encoded, decoded = tmp / "source.rgbv", tmp / "encoded.vvf", tmp / "decoded.rgbv"
        source.write_bytes(b"RGBV" + struct.pack("<5I", 4, 4, 1, 24, 4) + bytes([10, 20, 30]) * 16 * 4)
        call(client, "encode", "quic", "--input", source, "--output", encoded)
        call(client, "decode", "tcp", "--input", encoded, "--output", decoded)
        assert decoded.read_bytes() == source.read_bytes()
        malformed = tmp / "malformed.rgbv"
        malformed.write_bytes(b"RGBV" + struct.pack("<5I", 1, 1, 1, 24, 65) + bytes(65 * 3))
        assert call(client, "encode", "quic", "--input", malformed, "--output", tmp / "bad.vvf", ok=False).returncode != 0
        assert not (tmp / "bad.vvf").exists()
        command(CTL, "revoke", "--state", worker, "--node", client_id)
        time.sleep(0.7)
        assert call(client, "capabilities", "tcp", ok=False).returncode != 0
        command(CTL, "trust", "--state", worker, "--cert", client / "cert.der")
        assert "encode-brick" in call(client, "capabilities", "tcp").stdout
    finally:
        stop(proc)
    # UDP absent: automatic client falls back to authenticated TLS/TCP.
    proc = start("tcp")
    try:
        assert "encode-brick" in call(client, "capabilities", "auto").stdout
    finally:
        stop(proc)
    print(json.dumps({"persistent_identity": True, "fingerprint_pinned_pairing": True,
        "unknown_client_rejected": True, "lan_discovery": True, "trusted_auto_selection": True,
        "quic": True, "tls_tcp": True, "tcp_fallback": True, "remote_encode_decode_exact": True,
        "out_of_profile_request_rejected": True, "live_revocation": True}, indent=2))
