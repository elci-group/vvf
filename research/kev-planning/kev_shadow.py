"""Kev System One shadow client; never participates in candidate selection."""
import argparse
import json
import math
import multiprocessing
import urllib.request

CANDIDATES = ("programme", "replan", "samples")
MAX_BYTES = 65536
FIELD_FEATURES = {"gate_density", "constant_coverage", "linear_coverage", "raw_coverage", "piecewise_coverage"}


def source_features(stream, width, height, frames):
    """At most 256 adjacent-frame comparisons (1536 bytes read), constant space.

    Requires seekable packed RGB24 input. Native-resolution samples only; this
    statistic is advisory and cannot establish reconstruction correctness.
    """
    dimensions = dict(width=width, height=height, frames=frames)
    request(dimensions)  # Validate sizes before seeking or multiplying offsets.
    pixels = width * height
    expected = pixels * frames * 3
    stream.seek(0, 2)
    if stream.tell() != expected:
        raise ValueError("RGB file length does not match dimensions")
    same = delta = tested = 0
    for frame in range(min(frames - 1, 16)):
        for sample in range(min(pixels, 16)):
            pixel = sample * pixels // min(pixels, 16)
            stream.seek((frame * pixels + pixel) * 3)
            before = stream.read(3)
            stream.seek(((frame + 1) * pixels + pixel) * 3)
            after = stream.read(3)
            if len(before) != 3 or len(after) != 3:
                raise ValueError("truncated RGB input")
            same += before == after
            delta += sum(abs(a-b) for a, b in zip(before, after))
            tested += 1
    return {**dimensions, "sampled_pairs": tested,
            "repeated_fraction": same / tested if tested else 0.0,
            "mean_absolute_delta": delta / (tested * 3 * 255) if tested else 0.0}


def request(features):
    dimensions = {"width", "height", "frames"}
    sampled = {"sampled_pairs", "repeated_fraction", "mean_absolute_delta"}
    if set(features) not in (dimensions, dimensions | sampled, dimensions | sampled | FIELD_FEATURES):
        raise ValueError("unexpected feature schema")
    if any(type(features[k]) is not int or not 1 <= features[k] <= 65536 for k in dimensions):
        raise ValueError("invalid dimensions")
    if sampled <= set(features):
        if type(features["sampled_pairs"]) is not int or not 0 <= features["sampled_pairs"] <= 256:
            raise ValueError("invalid sample count")
        for key in ("repeated_fraction", "mean_absolute_delta"):
            v = features[key]
            if type(v) not in (float, int) or not math.isfinite(v) or not 0 <= v <= 1:
                raise ValueError("invalid source feature")
    if FIELD_FEATURES <= set(features):
        for key in FIELD_FEATURES:
            v=features[key]
            if type(v) not in (int,float) or not math.isfinite(v) or not 0 <= v <= 1:
                raise ValueError("invalid initial-field feature")
        if features["gate_density"] <= 0 or not math.isclose(sum(features[k] for k in FIELD_FEATURES if k!="gate_density"),1,abs_tol=1e-9):
            raise ValueError("invalid field coverage")
    schema = "vvf.kev/v3" if FIELD_FEATURES <= set(features) else "vvf.kev/v2"
    return {"model": "kev-latest", "state": {"feature_schema": schema, **features},
            "questions": {"representation": {"type": "choice",
                "instructions": "Which lossless VVF candidate is likely to have the smallest serialized size? Features may be insufficient; provide your best estimate. repeated_fraction measures identical adjacent-frame RGB triples; mean_absolute_delta is the average absolute channel change divided by 255. Both use bounded spatial and temporal samples, not the full source." + (" If present, gate_density is initial gate count per source sample; constant_coverage, linear_coverage, raw_coverage and piecewise_coverage are fractions of exact source samples covered by those initial gate kinds. They describe an existing plan, before any representation has been entropy-coded." if schema == "vvf.kev/v3" else ""),
                "criteria": {"programme": "Existing temporal constant, linear and raw gates",
                             "replan": "Replan temporal gates with gate-sparse costs",
                             "samples": "Entropy-coded reconstructed RGB samples"}}}}

def parse_response(response):
    if response.get("model") != "kev-latest": raise ValueError("wrong model alias")
    answers = response["answers"]
    if set(answers) != {"representation"}: raise ValueError("wrong questions")
    answer = answers["representation"]
    if answer["type"] != "choice": raise ValueError("wrong answer type")
    probabilities = answer["probabilities"]
    if set(probabilities) != set(CANDIDATES): raise ValueError("incomplete or unknown candidates")
    def valid(v):
        return type(v) in (int, float) and math.isfinite(v) and 0 <= v <= 1
    if not all(valid(v) for v in probabilities.values()) or not math.isclose(sum(probabilities.values()), 1, abs_tol=.001):
        raise ValueError("invalid probabilities")
    if not valid(answer["confidence"]): raise ValueError("invalid confidence")
    if answer["choice"] not in CANDIDATES or probabilities[answer["choice"]] < max(probabilities.values()):
        raise ValueError("inconsistent choice")
    ranking = sorted(CANDIDATES, key=lambda c: (-probabilities[c], CANDIDATES.index(c)))
    return {"schema": "vvf.kev.shadow/v1", "ranking": ranking,
            "probabilities": probabilities, "confidence": answer["confidence"],
            "influences_encoding": False}

def _worker(connection, endpoint, payload, expected_run, timeout):
    try:
        # Bound the stdlib-only client; this does not bound the model server.
        import resource
        resource.setrlimit(resource.RLIMIT_AS, (256*1024*1024, 256*1024*1024))
        def fetch(path, body=None):
            req = urllib.request.Request(endpoint.rstrip("/")+path, data=body,
                headers={"Content-Type": "application/json"})
            with urllib.request.urlopen(req, timeout=timeout) as response:
                data = response.read(MAX_BYTES+1)
            if len(data) > MAX_BYTES: raise ValueError("oversized response")
            return json.loads(data)
        models = fetch("/v1/models")["models"]
        if not any(m.get("name") == "kev-latest" and m.get("run") == expected_run for m in models):
            raise ValueError("unexpected served checkpoint")
        answer = parse_response(fetch("/v1/systemone", json.dumps(payload).encode()))
        answer["reported_run"] = expected_run
        connection.send(answer)
    except Exception as error:
        connection.send({"fallback": type(error).__name__, "influences_encoding": False})
    finally:
        connection.close()

def advise(endpoint, features, expected_run, timeout=3):
    payload = request(features)
    if not 0 < timeout <= 30: raise ValueError("timeout must be 0..30 seconds")
    ctx = multiprocessing.get_context("spawn")
    parent, child = ctx.Pipe(duplex=False)
    worker = ctx.Process(target=_worker, args=(child, endpoint, payload, expected_run, timeout))
    worker.start()
    child.close()
    try:
        return parent.recv() if parent.poll(timeout) else {"fallback": "Timeout", "influences_encoding": False}
    finally:
        if worker.is_alive(): worker.terminate()
        worker.join(1)
        if worker.is_alive(): worker.kill(); worker.join()
        parent.close()

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--endpoint")
    parser.add_argument("--expected-run")
    parser.add_argument("--rgb")
    parser.add_argument("--width", type=int, default=128)
    parser.add_argument("--height", type=int, default=128)
    parser.add_argument("--frames", type=int, default=16)
    args = parser.parse_args()
    features = {"width": args.width, "height": args.height, "frames": args.frames}
    if args.rgb:
        with open(args.rgb, "rb") as stream:
            features = source_features(stream, **features)
    if args.endpoint and not args.expected_run: parser.error("--expected-run is required")
    print(json.dumps(advise(args.endpoint, features, args.expected_run) if args.endpoint else request(features), indent=2))
