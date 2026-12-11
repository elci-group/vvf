# DX-1 Luna sprint

> **In short:** A historical record of the first networked-worker sprint: persistent identities, mutual TLS, LAN discovery, and one remote exact brick encode over TCP. The [networking guide](networking.md) supersedes it and has the current commands.

Historical TCP-first sprint record. The subsequent [networking guide](networking.md)
supersedes its transport/pairing limitations and documents current commands.

Goal: deliver runnable vvfd/vvfctl with persistent identity, mutual TLS 1.3,
explicit certificate enrollment, LAN advertisement/discovery, capability negotiation
and a bounded exact brick operation over the TCP fallback transport.

Luna lane A owns identity persistence and pinned mutual TLS. Lane B owns mDNS
advertisement/discovery with minimal records. Lane C owns bounded operation framing
and exact brick execution. The coordinator owns CLI integration, source/manifest
changes, security review and end-to-end verification. Each lane uses separate files.

Exit checks: two independent worker identities reconnect after restart; an unknown
certificate is rejected; enrolled client can request capabilities and exact encode;
returned media reconstructs samples; malformed/oversized requests fail; discovered
peers are never implicitly trusted. Default codec builds retain no network deps.
The LAN adapter uses `_vvf-dx._tcp.local.` and honestly advertises `tls-tcp`.
QUIC preference, canonical CBOR payloads, automatic coordinator encode/play,
cross-platform execution, persistent checkpoints, cancellation during computation
and enterprise scaling remain later integration and qualification work.

## Delivered workflow

Build/install the optional binaries from the repository root. A fresh clone
needs `cargo fetch --locked` once before the offline Baby recipes. Mesut is pinned
to its upstream revision; no sibling checkout is required. If Baby is unavailable,
`cargo build --release --locked -p vvf-network --bins` produces both binaries in
`target/release/`.

```sh
baby --recipe .baby-dx-vvfd.toml --install-dir "$PWD/bin" --no-clean --no-boar
baby --recipe .baby-dx-vvfctl.toml --install-dir "$PWD/bin" --no-clean --no-boar
bin/vvfd init --state /private/worker
bin/vvfctl init --state /private/client
# Exchange cert.der through a trusted channel and compare printed node IDs.
bin/vvfctl trust --state /private/worker --cert /private/client/cert.der
bin/vvfctl trust --state /private/client --cert /private/worker/cert.der
bin/vvfd serve --state /private/worker --lan
bin/vvfctl discover
bin/vvfctl capabilities --state /private/client --peer WORKER_IP:7443
bin/vvfctl encode --state /private/client --peer WORKER_IP:7443 --input small.rgbv --output result.vvf
```

Use actual local/securely transferred certificate paths in the enrollment commands.
The worker identity and enrolled certificates persist in its state directory.
Connections use mutual TLS 1.3 with peer certificate trust, and expose hardware
capabilities only after TLS authentication. Unix state/key permissions are 0700/0600.
Remove an enrolled peer certificate from `STATE/peers/` and restart the worker to
revoke it; live reload and active-session revocation are not implemented.

The worker executes one request at a time with socket timeouts. The only executable
operation is exact scalar brick encoding with <=64 frames, <=65536 pixels,
8 MiB frame/source/output bounds and a 10-million-unit codec work budget. The
client checks source reconstruction exactly before creating a new output file.
An unknown client certificate is rejected before operation dispatch. This MVP
has no remote shell, native-code upload, automatic address selection, checkpoint
recovery, concurrent scheduler or playback integration. Its limits are codec
accounting and socket deadlines; OS sandbox/RSS/time enforcement remain pending.
The one-shot payload profile is explicit binary, not canonical CBOR, and is
experimental. Default `vvf` codec dependency trees exclude the network crate.

## Sprint validation

`python3 tools/dx_network_smoke.py` creates temporary worker/client/stranger
identities, verifies persisted worker identity, enrolls the client on both ends,
starts a real TCP/TLS worker, rejects the unknown client, discovers the worker
via mDNS, reconnects for capabilities and performs source-verified remote encode.
[Machine-readable result](evidence/dx-network-smoke.json) records these outcomes.
This uses two local processes and real multicast/TLS, not multiple physical
machines. Cross-platform and enterprise release gates remain unqualified.

The sprint completed its exit checks on Linux using real local TCP/TLS and mDNS.
The seven network tests, 47 feature-enabled execution tests, targeted network
Clippy, formatting and installed-binary smoke checks pass. The full workspace
debug regression suite also passed. The default codec tree was inspected and
contains no rustls/mdns/rcgen/sha2/network dependency. The wider repository `uni`
snapshot is still 73/100 provisional, below the required 80; its Poka/Traci
configuration mismatch and wider findings remain open. No cross-platform or
production gate is marked accepted from this single-machine sprint.

[Delivery report](evidence/dx-network-delivery.json) and
[analysis snapshot](evidence/dx-network-uni.json) retain validation outcomes.
