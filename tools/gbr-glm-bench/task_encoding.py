"""Lossless prompt encodings checked against the full canonical task descriptor."""


def encode_task(task, manifest):
    encoding = manifest.get("task_encoding") or "full"
    if encoding == "full":
        return task, ""
    w, h, frames = (task[k] for k in ("width", "height", "frames"))
    gates = task["gates"]
    if len(gates) != w * h or not gates:
        raise ValueError("compact task requires complete spatial gates")
    header = {k: task[k] for k in ("id", "width", "height", "frames")}
    if encoding == "shared_gate_v1":
        if any(gate != gates[0] for gate in gates):
            raise ValueError("shared gate encoding is not exact for this task")
        return header | {"shared_gate": gates[0]}, (
            "\nshared_gate is independently owned by every spatial pixel. Evaluate the same gate "
            "at tick t for every x,y; it is not a single-pixel task.\n")
    if encoding in ("spatial_affine_v1", "spatial_affine_repeat_v1", "spatial_affine_mod256_v1"):
        affine = manifest.get("affine_contract", {})
        allowed_frames = (2, 4) if encoding == "spatial_affine_repeat_v1" else (1,)
        if frames not in allowed_frames or set(affine) != {"origin", "step_x", "step_y"}:
            raise ValueError("spatial affine frame depth or integer descriptor unsupported")
        if any(not isinstance(v, list) or len(v) != 3 or any(type(c) is not int for c in v)
               for v in affine.values()):
            raise ValueError("affine coefficients must be three integer RGB channels")
        for y in range(h):
            for x in range(w):
                rgb = [affine["origin"][c] + x * affine["step_x"][c] + y * affine["step_y"][c] for c in range(3)]
                if encoding == "spatial_affine_mod256_v1":
                    rgb = [c % 256 for c in rgb]
                if any(not 0 <= c <= 255 for c in rgb) or gates[y*w+x] != {"kind": "constant", "rgb": rgb}:
                    raise ValueError("affine encoding does not match canonical task gates")
        if encoding == "spatial_affine_mod256_v1":
            contract = ("\nFor spatial_affine, RGB(x,y)=(origin+x*step_x+y*step_y) modulo 256, "
                        "componentwise with nonnegative residues 0..255, at one temporal sample. "
                        "Modulo defines source values only: generated ramps must stay within RGB8 "
                        "without wrapping. Split ramps at discontinuities. Output remains row-major.\n")
        elif encoding == "spatial_affine_v1":
            contract = ("\nFor spatial_affine, RGB(x,y)=origin+x*step_x+y*step_y, componentwise exact "
                        "integer arithmetic, at the single temporal sample. Output remains row-major.\n")
        else:
            contract = ("\nFor spatial_affine, RGB(x,y,t)=origin+x*step_x+y*step_y, componentwise exact "
                        "integer arithmetic. This same spatial gradient repeats unchanged at every tick "
                        "t=0..frames-1; there is no temporal term. Emit complete row-major frames in "
                        "increasing tick order, with width*height pixels per frame. Backward reference "
                        "copies may reuse already emitted pixels.\n")
        return header | {"spatial_affine": affine}, contract
    raise ValueError("unknown task encoding")
