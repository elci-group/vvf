#!/usr/bin/env python3
"""Opt-in, one-shot Mistral GLM research transport. No paid retries or decoder integration.

All budget reservations remain charged to the local research limit, including
failures. Reservations are conservative guards, NOT billed-cost measurements.
Reconcile provider invoices separately. No model-generated code is executed.
"""
import argparse
import fcntl
import hashlib
import json
import os
import re
from pathlib import Path
import sqlite3
import time
import urllib.error
import urllib.request
import uuid

from protocol_schema import candidate_schema
from task_encoding import encode_task

MAX_BYTES = 1024 * 1024
ENDPOINT = "https://api.mistral.ai/v1/chat/completions"
ZAI_ENDPOINT = "https://api.z.ai/api/paas/v4/chat/completions"
OPENROUTER_ENDPOINT = "https://openrouter.ai/api/v1/chat/completions"
RESERVE_MICRO_USD = 250_000
SYSTEM = """You reconstruct exact integer RGB blocks without external tools.
Return only one JSON object with task_id,width,height,frames copied from the task,
and result. Flatten pixels frame-major, then row-major, RGB channel order.
Constant gates repeat their rgb. Linear gates interpolate first to last at ticks
0..frames-1. For signed differences use nearest integer, ties away from zero,
then add to first. Never clip, wrap, omit, or approximate channel values.
No Markdown, tools, shell, network, or general-purpose code.
"""
FORMATS = {
    "r0": 'result={"type":"r0","pixels":[[R,G,B],...]} with every pixel enumerated.',
    "r1": '''result={"type":"r1","instructions":[...]}.
Allowed instructions only: {"op":"span","count":N,"rgb":[R,G,B]},
{"op":"ramp","count":N,"first":[R,G,B],"step":[dR,dG,dB]},
{"op":"copy","start":I,"count":N}.
Ramp emits first+i*step for i=0..N-1, signed integer arithmetic; all results 0..255.
Copy references an already emitted non-overlapping range. Counts positive.
Exactly width*height*frames pixels must be emitted. No loops or other operations.''',
    "r3": '''result={"type":"r3","corrections":[{"index":I,"delta":[dR,dG,dB]},...]}.
Base pixels are provided independently. Return only changed pixels, sorted by
unique increasing zero-based index. exact=base+delta with integer arithmetic,
no saturation or wrapping. Every resulting channel must be 0..255.''',
}


def read_json(path):
    with open(path, "rb") as stream:
        data = stream.read(2 * MAX_BYTES + 1)
    if len(data) > 2 * MAX_BYTES:
        raise ValueError("input exceeds 1 MiB")
    return json.loads(data)


def private_write(path, data):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "wb") as stream:
        stream.write(data)


def reserve(path, request_id, ceiling_micro, amount=RESERVE_MICRO_USD):
    """Serialize all reservations. Never auto-release uncertain/failed charges."""
    if not 0 < ceiling_micro <= 55_000_000:
        raise ValueError("authorised budget must be positive and at most USD55")
    if amount not in (RESERVE_MICRO_USD, 20_000):
        raise ValueError("unsupported reservation amount")
    fd = os.open(path, os.O_CREAT | os.O_RDWR, 0o600)
    os.close(fd)
    with sqlite3.connect(path, timeout=5) as db:
        db.execute("BEGIN IMMEDIATE")
        db.execute("CREATE TABLE IF NOT EXISTS reservations (request_id TEXT PRIMARY KEY, micro_usd INTEGER NOT NULL)")
        used = db.execute("SELECT COALESCE(SUM(micro_usd),0) FROM reservations").fetchone()[0]
        if used + amount > ceiling_micro:
            raise ValueError("research budget exhausted; failed attempts also consume reservations")
        db.execute("INSERT INTO reservations VALUES (?,?)", (request_id, amount))


def reservation_amount(manifest, payload):
    profile = manifest.get("reservation_profile")
    if profile is None:
        return RESERVE_MICRO_USD
    if profile != "mistral_flash_bounded_20mill_v1":
        raise ValueError("unknown reservation profile")
    data = json.loads(payload)
    route = data.get("provider", {})
    if (manifest.get("endpoint") != OPENROUTER_ENDPOINT or data.get("model") != "z-ai/glm-5.3-flash"
            or route.get("only") != ["mistral"] or route.get("allow_fallbacks") is not False
            or route.get("max_price") != {"prompt": 0.15, "completion": 0.5, "request": 0}
            or data.get("max_tokens") not in (4096, 16384) or len(payload) > 8192):
        raise ValueError("bounded reservation route/price/token/byte limits violated")
    # <=8192 request bytes, fixed text/schema-only chat and <=16384 completion
    # tokens. USD0.02 exceeds the output ceiling USD0.008192 plus USD0.0012288
    # for bytewise input tokenisation, with >USD0.010 for fixed chat overhead.
    return 20_000


def acquire_serial_slot(ledger):
    """P0 concurrency=1 per programme ledger, including across client processes."""
    fd = os.open(str(ledger) + ".lock", os.O_CREAT | os.O_RDWR, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BaseException:
        os.close(fd)
        raise
    return fd


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise ValueError("provider redirects prohibited")


def provider_error_code(error):
    """Retain only a bounded numeric code; never provider text or bearer echoes."""
    try:
        raw = error.read(4096)
        code = str(json.loads(raw).get("error", {}).get("code", ""))
        return code if re.fullmatch(r"[0-9]{1,12}", code) else None
    except Exception:
        return None


def make_payload(manifest, task, representation, base=None):
    model = manifest.get("model")
    endpoint = manifest.get("endpoint")
    mistral = endpoint == ENDPOINT and model == "zai-glm-5-3-flash"
    zai = endpoint == ZAI_ENDPOINT and model in ("glm-5.3-flash", "glm-4.7-flash")
    openrouter = endpoint == OPENROUTER_ENDPOINT and model == "z-ai/glm-5.3-flash"
    if not (mistral or zai or openrouter):
        raise ValueError("provider/model not allowlisted in P0")
    effort = manifest.get("reasoning_effort")
    if effort not in (("non-thinking", "thinking") if model == "glm-4.7-flash" else ("low", "high")):
        raise ValueError("P0 permits low/high for GLM-5.3; medium/max are not enabled")
    # Availability can be probed with opaque hosted provenance, but cannot pass G0.
    for key in ("checkpoint_revision", "tokenizer", "quantisation"):
        if key not in manifest:
            raise ValueError("manifest must explicitly record provenance, including unknowns")
    if representation not in FORMATS:
        raise ValueError("unsupported representation")
    if representation == "r3" and base is None:
        raise ValueError("R3 requires an independently supplied base")
    encoded_task, encoding_contract = encode_task(task, manifest)
    user = {"task": encoded_task}
    if base is not None:
        user["base_pixels"] = base
    max_tokens = manifest.get("max_tokens")
    if max_tokens is None:
        max_tokens = 4096
    if type(max_tokens) is not int or max_tokens not in (4096, 16384):
        raise ValueError("research token cap must be 4096 or explicitly configured 16384")
    payload = {
        "model": manifest["model"], "reasoning_effort": effort, "max_tokens": max_tokens,
        "temperature": 0,
        "stream": False,
        "messages": [{"role": "system", "content": SYSTEM + FORMATS[representation] + encoding_contract},
                     {"role": "user", "content": json.dumps(user, separators=(",", ":"))}],
    }
    if zai:
        payload.update(temperature=0.2, do_sample=False,
                       thinking={"type": "disabled" if effort == "non-thinking" else "enabled"})
        if model == "glm-4.7-flash":
            payload.pop("reasoning_effort")
    if manifest.get("structured_json", False):
        payload["response_format"] = {"type": "json_object"}
    contract = manifest.get("response_contract", "legacy")
    if contract not in ("legacy", "schema_v1", "schema_v2"):
        raise ValueError("unknown response contract")
    if contract in ("schema_v1", "schema_v2"):
        if contract == "schema_v2":
            payload["messages"][0]["content"] += (
                "\nOutput index ((t*height)+y)*width+x is gate[y*width+x] evaluated at tick t. "
                "Emit every spatial pixel of frame t before any pixel of frame t+1. "
                "Do not place all temporal samples of one spatial pixel next to each other.\n")
        schema = candidate_schema(task, representation)
        payload["messages"][0]["content"] += (
            "\nThe entire response must match this schema. There is no answer wrapper.\n" +
            json.dumps(schema, separators=(",", ":")))
        if zai:
            payload["response_format"] = {"type": "json_object"}
        else:
            payload["response_format"] = {"type": "json_schema", "json_schema": {
                "name": "vvf_gbr_candidate", "strict": True, "schema": schema}}
    if openrouter:
        payload.pop("reasoning_effort")
        payload["reasoning"] = {"effort": effort, "exclude": True}
        payload["provider"] = {"only": ["mistral"], "allow_fallbacks": False,
                               "require_parameters": True, "data_collection": "deny"}
        if manifest.get("reservation_profile") == "mistral_flash_bounded_20mill_v1":
            payload["provider"]["max_price"] = {"prompt": 0.15, "completion": 0.5, "request": 0}
    encoded = json.dumps(payload, separators=(",", ":")).encode()
    if len(encoded) > 65536:
        raise ValueError("P0 request exceeds 64 KiB; dimensional escalation not authorised")
    return encoded


def send(payload, key, endpoint=ENDPOINT):
    if endpoint not in (ENDPOINT, ZAI_ENDPOINT, OPENROUTER_ENDPOINT):
        raise ValueError("untrusted endpoint")
    # No redirects or environment-configured proxy can receive the bearer key.
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    request = urllib.request.Request(endpoint, data=payload, method="POST", headers={
        "Authorization": "Bearer " + key, "Content-Type": "application/json"})
    with opener.open(request, timeout=60) as response:
        raw = response.read(MAX_BYTES + 1)
        if len(raw) > MAX_BYTES:
            raise ValueError("provider response exceeds 1 MiB")
        return raw, response.headers.get("x-request-id")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest")
    parser.add_argument("task")
    parser.add_argument("output_dir")
    parser.add_argument("--representation", choices=FORMATS, default="r1")
    parser.add_argument("--base")
    parser.add_argument("--credential-file", type=Path,
                        help="explicitly authorised key file; read in process, never logged or copied")
    parser.add_argument("--authorize-paid", action="store_true")
    parser.add_argument("--authorize-transmission", action="store_true")
    parser.add_argument("--budget-micro-usd", type=int, default=0)
    parser.add_argument("--ledger", required=True, help="same ledger for the entire authorised programme")
    args = parser.parse_args()
    if not args.authorize_paid or not args.authorize_transmission:
        parser.error("explicit paid-inference and media-derived-data transmission authorisation required")
    if os.environ.get("VVF_GBR_DISABLE") == "1":
        parser.error("GBR emergency disablement is active")
    manifest = read_json(args.manifest)
    task = read_json(args.task)
    base = read_json(args.base) if args.base else None
    payload = make_payload(manifest, task, args.representation, base)
    reserved_amount = reservation_amount(manifest, payload)
    key_env = {ZAI_ENDPOINT: "ZAI_API_KEY", OPENROUTER_ENDPOINT: "OPENROUTER_API_KEY"}.get(manifest["endpoint"], "MISTRAL_API_KEY")
    key = args.credential_file.read_text().strip() if args.credential_file else os.environ.get(key_env)
    if not key:
        parser.error("provider credential is required")
    if any(ch.isspace() for ch in key):
        parser.error("credential must be a single bearer value")
    output = Path(args.output_dir)
    output.mkdir(mode=0o700, parents=True, exist_ok=True)
    request_id = str(uuid.uuid4())
    # Retain media-derived requests only in the explicitly authorised trace directory.
    private_write(output / (request_id + ".request.json"), payload)
    client_source = Path(__file__).read_bytes()
    schema_source = Path(__file__).with_name("protocol_schema.py").read_bytes()
    encoding_source = Path(__file__).with_name("task_encoding.py").read_bytes()
    private_write(output / (request_id + ".client-source.py"), client_source)
    private_write(output / (request_id + ".schema-source.py"), schema_source)
    private_write(output / (request_id + ".encoding-source.py"), encoding_source)
    record = {
        "request_id": request_id,
        "manifest": {k: manifest.get(k) for k in (
            "provider", "endpoint", "model", "checkpoint_revision", "tokenizer",
            "quantisation", "reasoning_effort", "structured_json", "response_contract",
            "provider_endpoint_label", "provenance_source", "task_encoding", "affine_contract", "max_tokens", "reservation_profile")},
        "task_id": task.get("id"),
        "representation": args.representation, "request_sha256": hashlib.sha256(payload).hexdigest(),
        "client_source_sha256": hashlib.sha256(client_source).hexdigest(),
        "schema_source_sha256": hashlib.sha256(schema_source).hexdigest(),
        "encoding_source_sha256": hashlib.sha256(encoding_source).hexdigest(),
        "manifest_sha256": hashlib.sha256(Path(args.manifest).read_bytes()).hexdigest(),
        "task_file_sha256": hashlib.sha256(Path(args.task).read_bytes()).hexdigest(),
        "base_file_sha256": hashlib.sha256(Path(args.base).read_bytes()).hexdigest() if args.base else None,
        "reserved_micro_usd": reserved_amount, "actual_billed_usd": None,
        "ttft_ns": None, "reasoning_tokens": None, "usage": None,
        "verified": False, "g0_pass": False, "live_accelerator_eligible": False,
        "started_unix_ns": time.time_ns(),
    }
    slot = acquire_serial_slot(args.ledger)
    try:
        reserve(args.ledger, request_id, args.budget_micro_usd, reserved_amount)
    except BaseException:
        os.close(slot)
        raise
    started = time.perf_counter_ns()
    code = 1
    try:
        private_write(output / (request_id + ".pending.json"), json.dumps(record, indent=2).encode())
        transport_started = time.perf_counter_ns()
        raw, provider_id = send(payload, key, manifest["endpoint"])
        record["transport_ns"] = time.perf_counter_ns() - transport_started
        private_write(output / (request_id + ".response.json"), raw)
        response = json.loads(raw)
        record.update(provider_request_id=provider_id, response_model=response.get("model"),
                      usage=response.get("usage"), response_provider=response.get("provider"),
                      generation_id=response.get("id"))
        allowed_response_models = {manifest["model"]}
        if manifest["endpoint"] == OPENROUTER_ENDPOINT:
            allowed_response_models.add("z-ai/glm-5.3-flash-20260826")
            if response.get("provider") != "Mistral":
                raise ValueError("unexpected inference provider")
        if response.get("model") not in allowed_response_models:
            raise ValueError("unexpected response model")
        choice = response["choices"][0]
        record["finish_reason"] = choice.get("finish_reason")
        if choice.get("finish_reason") != "stop":
            raise ValueError("incomplete response")
        candidate = choice["message"]["content"]
        if not isinstance(candidate, str):
            raise ValueError("non-text candidate")
        # Structural/correctness checks are exclusively the Rust replay tool's job.
        private_write(output / (request_id + ".candidate.json"), candidate.encode())
        record["status"] = "candidate_pending_V1_V2"
        code = 0
    except Exception as error:
        # Never write exception messages or HTTP error bodies: they may contain keys/media.
        record["status"] = "failed"
        record["error_type"] = type(error).__name__
        record["http_status"] = error.code if isinstance(error, urllib.error.HTTPError) else None
        if isinstance(error, urllib.error.HTTPError):
            record["provider_error_code"] = provider_error_code(error)
        elif isinstance(error, urllib.error.URLError):
            reason = error.reason
            record["network_error_type"] = type(reason).__name__
            number = getattr(reason, "errno", None)
            record["network_errno"] = number if isinstance(number, int) else None
        if "transport_started" in locals():
            record["transport_ns"] = time.perf_counter_ns() - transport_started
    finally:
        os.close(slot)
        record["end_to_end_ns"] = time.perf_counter_ns() - started
        private_write(output / (request_id + ".record.json"), json.dumps(record, indent=2).encode())
    print(json.dumps({"request_id": request_id, "status": record["status"]}))
    return code


if __name__ == "__main__":
    raise SystemExit(main())
