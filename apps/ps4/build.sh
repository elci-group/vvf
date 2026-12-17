#!/usr/bin/env bash
set -euo pipefail
export DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1
cd "$(dirname "$0")"
S=${OO_PS4_TOOLCHAIN:-$HOME/.local/share/openorbis/v0.5.4/OpenOrbis/PS4Toolchain}
export OO_PS4_TOOLCHAIN="$S"
export LD_LLD=${LD_LLD:-$HOME/.local/opt/lld-18/root/usr/lib/llvm-18/bin/ld.lld}
export LD_LIBRARY_PATH="$HOME/.local/opt/openssl-1.1/root/usr/lib/x86_64-linux-gnu:${LD_LIBRARY_PATH:-}"
B=$S/bin/linux
id=IV0000-VVFA00002_00-VVFPLAYER0000002
cargo +nightly run --example demo
bash rust.sh
bash prepare.sh
bash link.sh
cd target
mkdir -p sce_sys/about sce_module
modules=(sce_module/libSceFios2.prx sce_module/libc.prx)
for module in "${modules[@]}"; do
    cp "$S/samples/graphics/$module" "$module"
done
cp "$S/samples/graphics/sce_sys/about/right.sprx" sce_sys/about/
"$B/create-fself" -in=player.elf -out=player.oelf --eboot eboot.bin --paid 0x3800000000000011
python3 ../check_layout.py eboot.bin
cp "$S/samples/graphics/Makefile" Makefile
make -B sce_sys/param.sfo TITLE="VVF Player" VERSION=01.18 TITLE_ID=VVFA00002 CONTENT_ID="$id"
# ATTRIBUTE 0x10000: CPU mode (7 CPU). The system launches the title with the
# shared 7th core (core 6); a title cannot opt in at run time (EPERM, v1.16).
"$B/PkgTool.Core" sfo_setentry sce_sys/param.sfo ATTRIBUTE --type Integer --maxsize 4 --value 65536
"$B/create-gp4" -out pkg.gp4 --content-id="$id" --files "eboot.bin ${modules[*]} sce_sys/about/right.sprx sce_sys/icon0.png sce_sys/param.sfo"
"$B/PkgTool.Core" pkg_build pkg.gp4 .
paella verify "$id.pkg" --content-id "$id"
# Verify the actual packaged files as well as the outer container.
check=$(mktemp -d "$PWD/verify.XXXXXXXX")
"$B/PkgTool.Core" pkg_extract --passcode 00000000000000000000000000000000 "$id.pkg" "$check"
for file in eboot.bin "${modules[@]}" sce_sys/about/right.sprx; do
    cmp "$file" "$check/uroot/$file"
done
