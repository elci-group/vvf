"""GBR protocol schema for provider formatting; Rust remains the admission oracle."""


def obj(properties):
    return {"type": "object", "properties": properties, "required": list(properties),
            "additionalProperties": False}


def integer(lo, hi):
    return {"type": "integer", "minimum": lo, "maximum": hi}


def array(items, lo, hi):
    return {"type": "array", "items": items, "minItems": lo, "maxItems": hi}


def literal(value):
    return {"type": "string" if isinstance(value, str) else "integer", "enum": [value]}


def candidate_schema(task, representation):
    dimensions = [task.get(k) for k in ("width", "height", "frames")]
    if any(type(v) is not int or v <= 0 for v in dimensions):
        raise ValueError("schema requires positive integer task dimensions")
    w, h, f = dimensions
    if w > 1024 or h > 1024 or f > 16 or w*h*f > 1_048_576:
        raise ValueError("schema task exceeds sandbox dimensions")
    task_id = task.get("id")
    if not isinstance(task_id, str) or not 1 <= len(task_id) <= 128:
        raise ValueError("schema task identity")
    n = w * h * f
    rgb = array(integer(0, 255), 3, 3)
    if representation == "r0":
        result = obj({"type": literal("r0"), "pixels": array(rgb, n, n)})
    elif representation == "r1":
        count = integer(1, n)
        instruction = {"anyOf": [
            obj({"op": literal("span"), "count": count, "rgb": rgb}),
            obj({"op": literal("ramp"), "count": count, "first": rgb,
                 "step": array(integer(-32768, 32767), 3, 3)}),
            obj({"op": literal("copy"), "start": integer(0, n - 1), "count": count}),
        ]}
        result = obj({"type": literal("r1"), "instructions": array(instruction, 1, min(n, 65536))})
    elif representation == "r3":
        correction = obj({"index": integer(0, n - 1),
                          "delta": array(integer(-32768, 32767), 3, 3)})
        result = obj({"type": literal("r3"), "corrections": array(correction, 0, min(n, 65536))})
    else:
        raise ValueError("unknown representation")
    return obj({"task_id": literal(task_id), "width": literal(w), "height": literal(h),
                "frames": literal(f), "result": result})
