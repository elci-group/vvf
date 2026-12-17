"""Check the executable headers embedded in an OpenOrbis SELF."""
import struct
import sys
from pathlib import Path

data = Path(sys.argv[1]).read_bytes()
base = data.index(b"\x7fELF")
offset = struct.unpack_from("<Q", data, base + 32)[0]
stride, count = struct.unpack_from("<HH", data, base + 54)
regions = []
for i in range(count):
    kind, flags, pos, addr, _, size, mem, align = struct.unpack_from(
        "<II6Q", data, base + offset + i * stride
    )
    if kind in (1, 0x61000010):
        if addr % 16384 or pos % 16384 or size > mem:
            sys.exit(f"Invalid PS4 segment at {addr:#x}")
        regions.append((addr, addr + mem))
regions.sort()
if len(regions) < 2 or any(a[1] > b[0] for a, b in zip(regions, regions[1:])):
    sys.exit("Missing or overlapping PS4 segments")
print("PS4 segment layout OK")
