//! Bounded research depth coding. Input and output use frame-major LE u16.
pub const MAX_RAW_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_FRAMES: usize = 256;
pub const RAW_MODE: u8 = 0;
pub const GATE_MODE: u8 = 1;

fn dimensions(pixels: usize, frames: usize) -> Result<(usize, usize), &'static str> {
    if pixels == 0 || !(1..=MAX_FRAMES).contains(&frames) {
        return Err("invalid depth dimensions");
    }
    let raw = pixels
        .checked_mul(frames)
        .and_then(|n| n.checked_mul(2))
        .filter(|&n| n <= MAX_RAW_BYTES)
        .ok_or("depth data exceeds budget")?;
    Ok((raw, pixels.div_ceil(4)))
}

fn reserve(len: usize) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len)
        .map_err(|_| "cannot allocate depth data")?;
    Ok(bytes)
}

fn raw_copy(samples: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut out = reserve(samples.len())?;
    out.extend_from_slice(samples);
    Ok(out)
}

fn sample(samples: &[u8], pixel: usize, frame: usize, pixels: usize) -> u16 {
    let at = (frame * pixels + pixel) * 2;
    u16::from_le_bytes([samples[at], samples[at + 1]])
}

fn step(first: u16, last: u16, frames: usize) -> Option<i32> {
    if frames < 3 || first == last {
        return None;
    }
    let diff = i32::from(last) - i32::from(first);
    let span = (frames - 1) as i32;
    (diff % span == 0).then_some(diff / span)
}

fn classify(samples: &[u8], pixel: usize, pixels: usize, frames: usize) -> (u8, usize) {
    let first = sample(samples, pixel, 0, pixels);
    let last = sample(samples, pixel, frames - 1, pixels);
    if first == last && (1..frames - 1).all(|t| sample(samples, pixel, t, pixels) == first) {
        return (0, 2);
    }
    if let Some(delta) = step(first, last, frames) {
        if (1..frames - 1).all(|t| {
            i32::from(sample(samples, pixel, t, pixels)) == i32::from(first) + delta * t as i32
        }) {
            return (1, 4);
        }
    }
    (2, frames * 2)
}

/// Encode exact depth, using raw if gates would not strictly reduce payload bytes.
pub fn encode(samples: &[u8], pixels: usize, frames: usize) -> Result<(u8, Vec<u8>), &'static str> {
    let (raw, tags) = dimensions(pixels, frames)?;
    if samples.len() != raw {
        return Err("invalid depth sample byte count");
    }
    if frames == 1 || tags + pixels * 2 >= raw {
        return Ok((RAW_MODE, raw_copy(samples)?));
    }
    // Record decisions so that the decoder's mode cannot imply an expanded payload.
    let mut bits = reserve(tags)?;
    bits.resize(tags, 0);
    let mut length = tags;
    for p in 0..pixels {
        let (tag, bytes) = classify(samples, p, pixels, frames);
        length += bytes;
        if length >= raw {
            return Ok((RAW_MODE, raw_copy(samples)?));
        }
        bits[p / 4] |= tag << (2 * (p % 4));
    }
    let mut payload = reserve(length)?;
    payload.extend_from_slice(&bits);
    for p in 0..pixels {
        match (bits[p / 4] >> (2 * (p % 4))) & 3 {
            0 => payload.extend_from_slice(&sample(samples, p, 0, pixels).to_le_bytes()),
            1 => {
                payload.extend_from_slice(&sample(samples, p, 0, pixels).to_le_bytes());
                payload.extend_from_slice(&sample(samples, p, frames - 1, pixels).to_le_bytes());
            }
            _ => {
                for t in 0..frames {
                    payload.extend_from_slice(&sample(samples, p, t, pixels).to_le_bytes());
                }
            }
        }
    }
    Ok((GATE_MODE, payload))
}

/// Decode raw samples or checked tagged pixel trajectories.
pub fn decode(
    mode: u8,
    payload: &[u8],
    pixels: usize,
    frames: usize,
) -> Result<Vec<u8>, &'static str> {
    let (raw, tags) = dimensions(pixels, frames)?;
    if mode == RAW_MODE {
        if payload.len() != raw {
            return Err("invalid raw depth byte count");
        }
        return raw_copy(payload);
    }
    if mode != GATE_MODE || payload.len() < tags + 2 * pixels || payload.len() >= raw {
        return Err("invalid compressed depth payload");
    }
    if pixels % 4 != 0 && payload[tags - 1] >> (2 * (pixels % 4)) != 0 {
        return Err("non-zero depth padding bits");
    }

    // Validate every tag, length, and endpoint before allocating the output.
    let mut pos = tags;
    for p in 0..pixels {
        let tag = (payload[p / 4] >> (2 * (p % 4))) & 3;
        match tag {
            0 => pos += 2,
            1 => {
                let endpoints = payload.get(pos..pos + 4).ok_or("truncated linear record")?;
                let a = u16::from_le_bytes([endpoints[0], endpoints[1]]);
                let b = u16::from_le_bytes([endpoints[2], endpoints[3]]);
                step(a, b, frames).ok_or("non-integral or degenerate depth ramp")?;
                pos += 4;
            }
            2 => pos += frames * 2,
            _ => return Err("unknown depth gate tag"),
        }
        if pos > payload.len() {
            return Err("truncated depth record");
        }
    }
    if pos != payload.len() {
        return Err("trailing depth payload");
    }

    let mut out = reserve(raw)?;
    out.resize(raw, 0);
    pos = tags;
    for p in 0..pixels {
        let tag = (payload[p / 4] >> (2 * (p % 4))) & 3;
        let a = u16::from_le_bytes([payload[pos], payload[pos + 1]]);
        if tag == 2 {
            for t in 0..frames {
                let at = (t * pixels + p) * 2;
                out[at..at + 2].copy_from_slice(&payload[pos..pos + 2]);
                pos += 2;
            }
        } else {
            let delta = if tag == 1 {
                let b = u16::from_le_bytes([payload[pos + 2], payload[pos + 3]]);
                step(a, b, frames).ok_or("non-integral or degenerate depth ramp")?
            } else {
                0
            };
            pos += if tag == 1 { 4 } else { 2 };
            for t in 0..frames {
                let at = (t * pixels + p) * 2;
                let value = u16::try_from(i32::from(a) + delta * t as i32)
                    .map_err(|_| "depth ramp outside u16")?;
                out[at..at + 2].copy_from_slice(&value.to_le_bytes());
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn all_gate_types_and_exact_up_down() {
        let input = le(&[
            65535, 10, 65535, 10, 65535, 13, 43690, 14, 65535, 16, 21845, 14, 65535, 19, 0, 20,
        ]);
        let (mode, payload) = encode(&input, 4, 4).unwrap();
        assert_eq!(mode, GATE_MODE);
        assert_eq!(payload[0], 0b10_01_01_00);
        assert_eq!(decode(mode, &payload, 4, 4).unwrap(), input);
    }

    #[test]
    fn nonintegral_ramp_and_size_fallback() {
        let input = le(&[0, 1, 3]);
        assert_eq!(encode(&input, 1, 3).unwrap(), (RAW_MODE, input.clone()));
        assert_eq!(decode(RAW_MODE, &input, 1, 3).unwrap(), input);
        let one_frame = le(&[0, 65535]);
        assert_eq!(encode(&one_frame, 2, 1).unwrap(), (RAW_MODE, one_frame));
    }

    #[test]
    fn malformed_and_bounded() {
        let input = le(&[10, 12, 14, 16]);
        let (m, p) = encode(&input, 1, 4).unwrap();
        for cut in 0..p.len() {
            assert!(decode(m, &p[..cut], 1, 4).is_err());
        }
        assert!(decode(m, &[1, 10, 0, 16, 0, 0], 1, 4).is_err());
        assert!(decode(m, &[1, 10, 0, 17, 0], 1, 4).is_err());
        assert!(decode(m, &[0b100, 10, 0], 1, 4).is_err());
        assert!(decode(m, &[3, 10, 0], 1, 4).is_err());
        assert!(decode(m, &[1, 10, 0, 10, 0], 1, 4).is_err());
        assert!(decode(2, &p, 1, 4).is_err());
        assert!(decode(RAW_MODE, &input[1..], 1, 4).is_err());
        assert!(decode(RAW_MODE, &[], usize::MAX, 4).is_err());
        assert!(encode(&[], 0, 0).is_err());
        assert!(encode(&[], 1, MAX_FRAMES + 1).is_err());
    }

    #[test]
    fn deterministic_generated_roundtrips() {
        let mut state = 12345u32;
        for pixels in 1..18 {
            for frames in 1..20 {
                let mut samples = Vec::new();
                for t in 0..frames {
                    for p in 0..pixels {
                        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                        let z = match p % 4 {
                            0 => 65535u16,
                            1 => 500 + t as u16 * 51,
                            2 => 64000 - t as u16 * 72,
                            _ => (state >> 16) as u16,
                        };
                        samples.extend_from_slice(&z.to_le_bytes());
                    }
                }
                let (m, p) = encode(&samples, pixels, frames).unwrap();
                assert!(p.len() <= samples.len());
                assert_eq!(decode(m, &p, pixels, frames).unwrap(), samples);
            }
        }
    }
}
