"""Use two source pairs (VVF + its independently retained corresponding RGBV)."""
import argparse
from contextlib import closing
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
from time import monotonic

from studio import inspect_file, Video
from studio_range import inspect_vvf, stream_vvf_range


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--vvf", required=True)
    p.add_argument("a_vvf", type=Path)
    p.add_argument("a_rgbv", type=Path)
    p.add_argument("b_vvf", type=Path)
    p.add_argument("b_rgbv", type=Path)
    p.add_argument("--window", type=int, required=True)
    a = p.parse_args()
    n = a.window
    fmt = inspect_file(a.a_rgbv)
    assert fmt.format() == inspect_file(a.b_rgbv).format()
    expected = Video(*fmt.format(), 2 * n)
    with tempfile.TemporaryDirectory() as temp:
        out = Path(temp) / "joined.vvf"
        wall = monotonic()
        trace = subprocess.check_output([a.vvf, "splice-tiles", out,
                                         a.a_vvf, str(n), str(2*n),
                                         a.b_vvf, "0", str(n)], text=True).strip()
        construct = monotonic() - wall
        assert Video(**inspect_vvf(a.vvf, out)) == expected
        h = hashlib.sha256(expected.header())
        verify = monotonic()
        with closing(stream_vvf_range(a.vvf, out, expected, 0, 2*n, 4)) as actual:
            for source, start in [(a.a_rgbv,n), (a.b_rgbv,0)]:
                with source.open("rb") as f:
                    f.seek(24 + start * fmt.frame_bytes)
                    for _ in range(n):
                        b = f.read(fmt.frame_bytes)
                        assert len(b) == fmt.frame_bytes and b == next(actual), "UHD sample mismatch"
                        h.update(b)
            assert next(actual, None) is None
        print(json.dumps(dict(trace=trace, width=fmt.width, height=fmt.height, frames=2*n,
                              input_timebase=[fmt.num,fmt.den], encoded_bytes=out.stat().st_size,
                              compared_sample_bytes=fmt.frame_bytes*2*n,
                              build_wall_seconds=construct, verify_wall_seconds=monotonic()-verify,
                              expected_rgbv_sha256=h.hexdigest()), indent=2))


if __name__ == "__main__":
    main()
