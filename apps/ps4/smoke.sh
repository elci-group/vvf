#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
core=${GOYA_PAELLA:-$HOME/goya-paella}/crates/paella/pollo/core
CARGO_PROFILE_RELEASE_PANIC=abort cargo +nightly build --release --lib
mkdir -p target/test-media
cp target/chime.vvfa target/demo.vvf target/test-media/
inc=(-Itarget -Itarget/host/usr/include -Itarget/host/usr/include/x86_64-linux-gnu)
gcc -O2 "${inc[@]}" -c smoke.c -o target/smoke.o
g++ -std=c++17 -O2 "${inc[@]}" -I"$core" menu.cpp "$core"/{bundle,compose,runtime,sha256}.cpp target/smoke.o target/release/libvvf_player.a -l:libSDL2-2.0.so.0 -ldl -lpthread -o target/smoke
SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy timeout "${SMOKE_TIMEOUT:-25}" target/smoke
