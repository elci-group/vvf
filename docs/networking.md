# VVF LAN networking

> **In short:** How to pair two machines and send exact encode and decode work between them, over QUIC or over TLS on TCP, with pinned fingerprints, single-use pairing codes and live revocation. It is an optional package: default builds contain no network code.

The optional vvf-network package provides authenticated LAN requests over QUIC,
with TLS TCP fallback, discovery, enrollment, revocation and canonical control
messages. The worker and controller must both use this version: ALPN
`vvf-np/1-cbor` intentionally rejects the earlier experimental binary profile.
Core codec packages retain no network dependency.

## Install and pair

Use a current stable Rust toolchain and the repository build recipes:

```sh
cargo fetch --locked
baby --recipe .baby-dx-vvfd.toml --install-dir "$PWD/bin" --no-clean --no-boar
baby --recipe .baby-dx-vvfctl.toml --install-dir "$PWD/bin" --no-clean --no-boar
# On the worker: creates persistent identity and a temporary pairing offer.
bin/vvfd pair-offer --state "$HOME/.local/share/vvf/worker" --lan
```

Compare the displayed worker node ID through a trusted channel. On the controller,
use that exact fingerprint and the displayed single-use 64-hex-character code:

```sh
bin/vvfctl pair --state "$HOME/.local/share/vvf/client" \
  --peer WORKER_IP:7444 --fingerprint WORKER_NODE_ID --code PAIRING_CODE
# On the worker after pairing:
bin/vvfd serve --state "$HOME/.local/share/vvf/worker" --lan
# On the controller:
bin/vvfctl discover
bin/vvfctl capabilities --state "$HOME/.local/share/vvf/client" --peer auto
bin/vvfctl encode --state "$HOME/.local/share/vvf/client" --peer auto \
  --input small.rgbv --output result.vvf
bin/vvfctl decode --state "$HOME/.local/share/vvf/client" --peer auto \
  --input result.vvf --output reconstructed.rgbv
```

Pairing is a separate temporary TLS 1.3 endpoint. The controller validates the
exact server fingerprint, certificate validity/name and handshake signature before
sending its random 256-bit token and certificate. The offer expires after three
minutes in the CLI, accepts at most five attempts and consumes the token once a
client pin is persisted, even if its acknowledgement is lost. Both peers store
certificate pins. Re-offer with a fresh token after interrupted enrollment.
Discovery never grants permission. Offline certificate exchange through `trust`
remains supported. Never share key.der; only cert.der is public.

## Transport and lifecycle

The worker defaults to loopback. `--lan` explicitly enables LAN binding and mDNS
advertisement. `--listen IP:PORT` changes the address (default7443 for work,
7444 for pairing). QUIC advertises `_vvf-dx._udp.local.`, TCP advertises
`_vvf-dx._tcp.local.`. TXT records contain only version, role, transport,
authentication requirement and opaque node ID. Address hints remain untrusted.

`--transport auto|quic|tcp` selects the transport. Auto serves UDP and TCP at the
same numeric port and tries QUIC first. Connection timeout/unavailability can
fall back to TCP; authentication/protocol failure cannot silently downgrade.
Explicit `--peer IP:PORT` or DNS hostname works where multicast cannot traverse
subnets. Auto selection filters discovered node IDs against enrolled pins and
tries a bounded set of addresses. An operation is sent only after connection
establishment; ambiguous operation failures are returned, not blindly retried.

Reusable library `transport::Client` connections retain authenticated sessions;
`request_many` supports at most four simultaneous QUIC streams with ordered
results, and TCP processes that batch in order. Bounded rustls config caches
retain session-ticket state across reconnects within a process. Caches invalidate
when the enrolled peer set changes. Work is never sent with 0-RTT.

Both sides compare the actual TLS leaf certificate with exact enrolled DER before
media requests. Worker configs reload on new connections. Established worker
sessions poll the pin store every500ms and close revoked connections; results are
checked again before transmission. Revocation blocks delivery but does not
preempt an already-running codec computation. Revoke a peer on the relevant
machine with:

```sh
bin/vvfctl peers --state STATE_DIR
bin/vvfctl revoke --state STATE_DIR --node PEER_NODE_ID
```

Each async transport record is a big-endian u32 byte length followed by one
52-byte VVF-NP envelope and payload. It is bounded to 8MiB+52 bytes before
allocation. There are at most16 authenticated sessions,16 active request buffers,
four compute operations and four bidirectional streams per QUIC connection.
Handshake timeout is3s; transport I/O timeout30s; idle QUIC timeout35s.
Independent QUIC control streams need not wait for the compute semaphore.

## Operations and protocol

[VVF-NP profile](../specs/vvf-np-v1.md) defines canonical flat CBOR maps, explicit
schema/protocol/operation versions, capability descriptions and structured errors.
Nonminimal integer encodings, indefinite lengths, nesting, duplicate/out-of-order
keys, unknown fields, unknown operations, unsupported versions and trailing bytes
are rejected. HELLO negotiates the supported profile before allocation of work.
The capability and encode/decode helpers also validate their response schemas.

Implemented operations are exact scalar brick encode and decode. Each is bounded
to64 frames,65536 pixels, less than8MiB source/result and10million codec work units.
Only container versions1–7 and13 are accepted for remote decode. The controller
verifies returned encode samples and compares returned decode bytes with the
local reference before creating output. This full local validation prioritizes
correctness; it does not demonstrate a performance benefit.

## Verification and remaining system scope

`tools/dx_network_smoke.py` launches real processes with temporary identities and
checks fingerprint-pinned enrollment, unknown-client denial, mDNS, trusted auto
selection, QUIC, TCP, automatic TCP fallback, exact encode/decode, malformed-profile
rejection and live revocation. Unit/integration tests additionally exercise reused
connections, bounded parallel requests, canonical malformed payloads, pairing
limits, and closing established sessions after revocation. Tests use loopback/LAN
interfaces on one Linux machine, not physical multi-device qualification.

This delivers the LAN network path for bounded operations. It does not complete
the wider distributed scheduler: automatic `vvf encode/play --distributed auto`,
large asset chunking/cache exchange, job leases/checkpoints over the wire,
mid-computation cancellation, enterprise enrollment/registries/coordinators and
platform services remain separate system work. TLS/config caches are process
local, not persisted session tickets. OS sandbox/resource enforcement and
cross-platform interoperability/security audit remain release requirements.
No100-worker or mobilisation target is claimed; DX release gates remain open.

Validation result: **426 workspace release tests passed**, including14 network
tests, plus installed-binary smoke, targeted Clippy, formatting and delivery
checks. [Release log](evidence/networking-tests.txt),
[network smoke](evidence/networking-smoke.json),
[delivery report](evidence/networking-delivery.json). The wider
[analysis snapshot](evidence/networking-uni.json) remains73/100 provisional, below
the required80, with existing wider findings and a Poka/Traci setup mismatch.
No release threshold was lowered.
