#!/usr/bin/env bash
set -euo pipefail
S=$OO_PS4_TOOLCHAIN
core=${GOYA_PAELLA:-$HOME/goya-paella}/crates/paella/pollo/core
cd target
flags=(--target=x86_64-pc-freebsd12-elf -I. -O2 -fPIC -funwind-tables -isysroot "$S" -isystem "$S/include")
"${CC:-clang}" "${flags[@]}" -c ../player.c -o player.o
objects=(player.o)
for src in ../menu.cpp "$core"/{bundle,compose,runtime,sha256}.cpp; do
  obj=$(basename "$src" .cpp).o
  "${CXX:-$HOME/.local/opt/llvm-18/bin/clang++}" "${flags[@]}" -isystem "$S/include/c++/v1" -I"$core" -std=gnu++17 -c "$src" -o "$obj"
  objects+=("$obj")
done
"${LD_LLD:-ld.lld}" "${objects[@]}" orbis/release/libvvf_player.a -o player.elf -m elf_x86_64 -pie --script "$S/link.x" --eh-frame-hdr -L"$S/lib" -lc -lkernel -lc++ -lSceUserService -lSceVideoOut -lSceAudioOut -lScePad -lSceSysmodule -lSDL2 -lm -lunwind "$S/lib/crt1.o"
