set -euo pipefail
mkdir -p target
# Use pthread keys for Rust TLS instead of an initialized TLS image.
rustc +nightly -Zunstable-options --print target-spec-json --target x86_64-unknown-freebsd | sed 's/"has-thread-local": true/"has-thread-local": false/' >target/orbis.json
RUSTFLAGS="-Ctarget-cpu=btver2 -Crelocation-model=pic -Cno-redzone=yes -Zplt=yes" cargo +nightly build -Zbuild-std=std,panic_abort --release -Zjson-target-spec --target target/orbis.json --lib
