#!/usr/bin/env python3
"""Read-only OpenRouter generation accounting; no inference and no retries."""
import argparse
import json
from pathlib import Path
import urllib.parse
import urllib.request

from provider import NoRedirect, MAX_BYTES, private_write


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("generation_id")
    p.add_argument("output", type=Path)
    p.add_argument("--credential-file", type=Path, required=True)
    a = p.parse_args()
    key = a.credential_file.read_text().strip()
    url = "https://openrouter.ai/api/v1/generation?" + urllib.parse.urlencode({"id": a.generation_id})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    request = urllib.request.Request(url, headers={"Authorization": "Bearer " + key})
    try:
        with opener.open(request, timeout=30) as response:
            raw = response.read(MAX_BYTES + 1)
        if len(raw) > MAX_BYTES:
            raise ValueError("response limit")
        data = json.loads(raw)["data"]
        private_write(a.output, raw)
        fields = ("model", "provider_name", "total_cost", "tokens_prompt", "tokens_completion",
                  "native_tokens_prompt", "native_tokens_completion", "native_tokens_reasoning",
                  "latency", "generation_time", "finish_reason")
        print(json.dumps({k: data.get(k) for k in fields}))
    except Exception as error:
        print(json.dumps({"status": "failed", "error_type": type(error).__name__}))
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
