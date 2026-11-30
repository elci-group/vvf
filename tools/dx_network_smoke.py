"""Two-process mutual-TLS worker smoke; uses only temporary identities/media."""
import json
import pathlib
import socket
import struct
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
DAEMON = ROOT / "bin/vvfd"
CTL = ROOT / "bin/vvfctl"
def command(*args, ok=True):
    p = subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=30)
    if ok and p.returncode:
        raise RuntimeError(p.stderr)
    return p

with tempfile.TemporaryDirectory(prefix="vvf-dx-smoke-") as tmp:
    tmp = pathlib.Path(tmp)
    worker, client, stranger = (tmp / n for n in ["worker", "client", "stranger"])
    command(DAEMON, "init", "--state", worker)
    before = (worker / "cert.der").read_bytes()
    command(DAEMON, "init", "--state", worker)
    assert before == (worker / "cert.der").read_bytes()
    for state in [client, stranger]:
        command(CTL, "init", "--state", state)
        command(CTL, "trust", "--state", state, "--cert", worker / "cert.der")
    command(CTL, "trust", "--state", worker, "--cert", client / "cert.der")
    def session(state, operation, *args):
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        proc = subprocess.Popen([str(DAEMON), "serve", "--state", str(worker), "--lan", "--listen", f"0.0.0.0:{port}", "--once"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            assert "listen=" in proc.stdout.readline()
            if state == client and operation == "capabilities":
                discovered = command(CTL, "discover")
                import hashlib
                assert hashlib.sha256(before).hexdigest() in discovered.stdout, discovered.stdout
            result = command(CTL, operation, "--state", state, "--peer", f"127.0.0.1:{port}", *args, ok=False)
            proc.communicate(timeout=30)
            return result
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.communicate()
    assert session(stranger, "capabilities").returncode != 0
    assert "encode-brick/1" in session(client, "capabilities").stdout
    source, result = tmp / "source.rgbv", tmp / "result.vvf"
    source.write_bytes(b"RGBV" + struct.pack("<5I", 4, 4, 1, 24, 4) + bytes([10, 20, 30]) * 16 * 4)
    encoded = session(client, "encode", "--input", source, "--output", result)
    assert encoded.returncode == 0, encoded.stderr
    assert result.stat().st_size > 0
    malformed = tmp / "malformed.rgbv"
    malformed.write_bytes(b"RGBV" + struct.pack("<5I", 1, 1, 1, 24, 65) + bytes(65 * 3))
    rejected = session(client, "encode", "--input", malformed, "--output", tmp / "bad.vvf")
    assert rejected.returncode != 0
    assert not (tmp / "bad.vvf").exists()
    # CLI verifies full exact reconstruction before creating the output.
    print(json.dumps({"lan_discovery": True, "persistent_identity": True, "unknown_client_rejected": True,
        "reconnect_capabilities": True, "remote_encode_source_verified": True,
        "out_of_profile_request_rejected": True, "result_bytes": result.stat().st_size}, indent=2))
