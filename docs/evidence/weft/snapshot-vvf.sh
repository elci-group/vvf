#!/usr/bin/env bash
# Historical (VVF-WEFT-001 W1/G14, 2026-12-10): ran in the standalone /home/sal/WEFT workspace
# against a frozen VVF snapshot. Now: `cargo build --release -p vvf-weft-cli` builds `weft` here.
# Freeze the VVF crates WEFT builds against (directive §23: frozen baseline).
# Copies the live working tree (committed + uncommitted) of the five crates the
# decoder needs into .baseline/vvf and records exactly what was copied.
set -euo pipefail
SRC="${1:-/home/sal/vvf}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
DST="$HERE/.baseline/vvf"
CRATES="vvf-core vvf-container vvf-decoder vvf-execution vvf-accelerators"
rm -rf "$DST"; mkdir -p "$DST/crates"
for c in $CRATES; do
  rsync -a --exclude target "$SRC/crates/$c" "$DST/crates/"
done
cp "$SRC/Cargo.lock" "$DST/Cargo.lock"
cat > "$DST/Cargo.toml" <<TOML
[workspace]
resolver = "2"
members = [$(for c in $CRATES; do printf '"crates/%s", ' "$c"; done)]

[workspace.package]
version = "0.0.1"
edition = "2021"
license = "MIT"
rust-version = "1.75"

[workspace.dependencies]
vvf-core = { path = "crates/vvf-core" }
vvf-container = { path = "crates/vvf-container" }
vvf-decoder = { path = "crates/vvf-decoder" }
vvf-execution = { path = "crates/vvf-execution" }
vvf-accelerators = { path = "crates/vvf-accelerators" }

[workspace.lints.rust]
unsafe_code = "forbid"

[workspace.lints.clippy]
all = "warn"
TOML
{
  echo "source=$SRC"
  echo "head=$(git -C "$SRC" rev-parse HEAD)"
  echo "dirty_files=$(git -C "$SRC" status --porcelain -- $(for c in $CRATES; do printf 'crates/%s ' "$c"; done) | wc -l)"
  echo "snapshot_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "tree_sha256=$(cd "$DST" && find crates -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1)"
} > "$DST/PROVENANCE"
cat "$DST/PROVENANCE"
