#!/usr/bin/env python3
"""Output-token-only analytic scenario. No inferred throughput or viability claim."""
import argparse
import json
import math


def scenario(width, height, fps, fraction, tokens_per_pixel, usd_per_million):
    values = (width, height, fps, fraction, tokens_per_pixel, usd_per_million)
    if not all(math.isfinite(v) and v >= 0 for v in values) or fraction > 1:
        raise ValueError("scenario inputs must be finite and nonnegative; fraction at most one")
    pixels = width * height * fps * fraction
    tokens = pixels * tokens_per_pixel
    per_second = tokens * usd_per_million / 1_000_000
    return {"classification": "theoretical_output_tokens_only", "pixels_per_second": pixels,
            "tokens_per_second": tokens, "usd_per_second": per_second,
            "usd_per_playback_hour": per_second * 3600,
            "usd_per_1000_concurrent_sessions_hour": per_second * 3600 * 1000,
            "usd_per_million_playback_hours": per_second * 3600 * 1_000_000,
            "excludes": ["input", "reasoning", "network", "verification", "failures", "infrastructure"],
            "measured": False}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--width", type=int, default=3840)
    p.add_argument("--height", type=int, default=2160)
    p.add_argument("--fps", type=float, default=24)
    p.add_argument("--fraction", type=float, default=.05)
    p.add_argument("--tokens-per-pixel", type=float, default=3)
    p.add_argument("--usd-per-million", type=float, default=.5)
    a = p.parse_args()
    print(json.dumps(scenario(a.width, a.height, a.fps, a.fraction,
                              a.tokens_per_pixel, a.usd_per_million), indent=2))
