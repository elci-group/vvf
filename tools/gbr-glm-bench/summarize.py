#!/usr/bin/env python3
"""Join immutable attempt/verification traces with every durable budget reservation."""
import argparse
from decimal import Decimal
import hashlib
import json
from pathlib import Path
import sqlite3

from provider import read_json


def summary(traces, ledger):
    rows = []
    seen = set()
    known_cost = Decimal(0)
    unknown_cost = 0
    accounting_count = 0
    accounting_total = Decimal(0)
    for path in sorted(traces.glob("*.record.json")):
        record = read_json(path)
        request_id = record["request_id"]
        if path.name != request_id + ".record.json" or request_id in seen:
            raise ValueError("duplicate or unbound attempt record")
        seen.add(request_id)
        request_path = traces / (request_id + ".request.json")
        if hashlib.sha256(request_path.read_bytes()).hexdigest() != record["request_sha256"]:
            raise ValueError("request trace digest mismatch")
        usage = record.get("usage") or {}
        cost = usage.get("cost")
        if cost is None:
            unknown_cost += 1
        else:
            amount = Decimal(str(cost))
            if not amount.is_finite() or amount < 0:
                raise ValueError("invalid usage cost")
            known_cost += amount
        verification_path = traces / (request_id + ".verification.json")
        verification = read_json(verification_path) if verification_path.exists() else None
        measurement = None
        if verification:
            measurement = verification.get("measurement")
            if measurement is None and "matching_channels" in verification:
                measurement = verification
        status = "request_failed" if record["status"] == "failed" else "verification_pending"
        if measurement is not None:
            status = "V2_exact" if measurement["exact"] else "V2_mismatch"
        elif verification:
            status = "V1_or_sandbox_rejected"
        candidate_path = traces / (request_id + ".candidate.json")
        if candidate_path.exists():
            response = read_json(traces / (request_id + ".response.json"))
            original = response["choices"][0]["message"]["content"].encode()
            if candidate_path.read_bytes() != original:
                raise ValueError("candidate differs from unmodified provider response")
        generation_path = traces / (request_id + ".generation.json")
        generation = None
        if generation_path.exists():
            data = read_json(generation_path)["data"]
            generation = {k: data.get(k) for k in (
                "model", "provider_name", "total_cost", "native_tokens_prompt", "native_tokens_completion",
                "native_tokens_reasoning", "tokens_prompt", "tokens_completion", "latency", "generation_time")}
            if data.get("total_cost") is not None:
                bill = Decimal(str(data["total_cost"]))
                if not bill.is_finite() or bill < 0 or (cost is not None and bill != Decimal(str(cost))):
                    raise ValueError("generation accounting cost discrepancy")
                accounting_count += 1
                accounting_total += bill
        manifest = record["manifest"]
        request = read_json(request_path)
        task = json.loads(request["messages"][1]["content"])["task"]
        lineage_path = traces / (request_id + ".lineage.json")
        lineage = read_json(lineage_path) if lineage_path.exists() else {}
        split_path = traces / (request_id + ".split-region.json")
        split = read_json(split_path) if split_path.exists() else {}
        rows.append({
            "request_id": request_id, "started_unix_ns": record["started_unix_ns"],
            "model": manifest["model"], "provider": manifest.get("provider"),
            "response_contract": manifest.get("response_contract") or "legacy",
            "structured_json": manifest.get("structured_json") or False,
            "task_encoding": manifest.get("task_encoding") or "full",
            "max_tokens": request.get("max_tokens"),
            "operation": lineage.get("operation"), "source_request_id": lineage.get("source_request_id"),
            "split_partitions": split.get("calls"), "split_part": split.get("part"),
            "split_row_origin": split.get("y0"), "strip_attempt_index": split.get("attempt_index",0) if split else None,
            "retry_of": split.get("retry_of"),
            "task_id": task["id"], "dimensions": [task["width"], task["height"], task["frames"]],
            "representation": record["representation"], "pipeline_status": status,
            "usage": record.get("usage"), "reported_cost_usd": cost,
            "transport_ns": record.get("transport_ns"), "end_to_end_ns": record.get("end_to_end_ns"),
            "error_type": record.get("error_type"), "http_status": record.get("http_status"),
            "provider_error_code": record.get("provider_error_code"),
            "network_error_type": record.get("network_error_type"), "network_errno": record.get("network_errno"),
            "measurement": measurement, "request_sha256": record["request_sha256"],
            "generation_accounting": generation,
            "candidate_sha256": hashlib.sha256(candidate_path.read_bytes()).hexdigest() if candidate_path.exists() else None,
            "admitted": False,
        })
    with sqlite3.connect(ledger.resolve().as_uri() + "?mode=ro", uri=True) as db:
        reservations = dict(db.execute("SELECT request_id,micro_usd FROM reservations"))
    if seen - set(reservations):
        raise ValueError("attempt missing budget reservation")
    missing = sorted(set(reservations) - seen)
    for request_id in missing:
        rows.append({"request_id": request_id, "pipeline_status": "no_final_record",
                     "reported_cost_usd": None, "admitted": False})
        unknown_cost += 1
    rows.sort(key=lambda r: r.get("started_unix_ns", 0))
    statuses = {}
    for row in rows:
        status = row["pipeline_status"]
        statuses[status] = statuses.get(status, 0) + 1
    reserved = sum(reservations.values())
    return {
        "programme": "VVF-GBR-002", "classification": "mixed_protocol_development_not_reliability_evidence",
        "attempts": len(reservations), "status_counts": statuses,
        "known_provider_reported_cost_usd": format(known_cost, "f"),
        "attempts_with_unknown_cost": unknown_cost, "complete_invoice_total_usd": None,
        "generation_accounting_records": accounting_count,
        "generation_accounting_reported_total_usd": format(accounting_total, "f"),
        "reserved_usd": format(Decimal(reserved) / 1_000_000, ".2f"),
        "reservation_budget_remaining_usd": format(Decimal(55_000_000 - reserved) / 1_000_000, ".2f"),
        "missing_final_records": missing, "g0_complete": False, "production_admitted": False,
        "note": "Reasoning tokens are a subset of completion tokens where reported; never charged twice. Known cost includes rejected candidates. Unknown cost is not zero.",
        "records": rows,
    }


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("traces", type=Path)
    p.add_argument("ledger", type=Path)
    p.add_argument("output", type=Path)
    a = p.parse_args()
    report = summary(a.traces, a.ledger)
    with a.output.open("x") as stream:
        json.dump(report, stream, indent=2)
        stream.write("\n")
    print(json.dumps({k: v for k, v in report.items() if k != "records"}))


if __name__ == "__main__":
    main()
