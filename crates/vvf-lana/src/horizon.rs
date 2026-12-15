// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Which samples segment the host keeps, and which later segments may be offered.
//!
//! A samples file restarts its models at each key. Frame 0 is a key. The
//! segment that contains the host cursor is the immediate work. A frame
//! inside that segment is reached by walking from its key. Later segments
//! start at keys the host has not entered. Those segments are the horizon.
//! Decoding one of them starts at its key. The host segment is not part of
//! that walk. The split is an assignment. It does not admit a picture.

use vvf_core::Limits;

use crate::Error;

/// Largest frame count this split will accept.
pub const MAX_FRAMES: u32 = 4_096;

/// One segment. `end` is exclusive. `key` is the first frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub key: u32,
    pub end: u32,
}

impl Segment {
    /// Frames in the segment.
    pub fn frames(self) -> u32 {
        self.end.saturating_sub(self.key)
    }
}

/// The open segment and the untouched segments after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub cursor: u32,
    pub host: Segment,
    pub horizon: Vec<Segment>,
}

impl Split {
    /// The host range and every offered range are separate, and each offer
    /// starts at a key after the cursor.
    pub fn disjoint(&self) -> bool {
        if self.host.key > self.cursor || self.cursor >= self.host.end || self.host.frames() == 0 {
            return false;
        }
        let mut next = self.host.end;
        for segment in &self.horizon {
            if segment.key != next || segment.key <= self.cursor || segment.frames() == 0 {
                return false;
            }
            next = segment.end;
        }
        true
    }

    /// An assignment is not an admitted picture.
    pub fn admits(&self) -> bool {
        let _ = self.cursor;
        false
    }
}

/// What a direct decode of one segment walked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walk {
    pub key: u32,
    pub decoded_frames: u32,
    pub emitted: u32,
}

/// Split `keys` at `cursor`.
///
/// `keys` are the key frames of one samples file. The first key is frame 0.
/// Keys are strictly increasing and each key is a frame of the file. The
/// returned host segment contains `cursor`. The horizon is every later
/// segment. A file with one key has an empty horizon.
pub fn split(frame_count: u32, keys: &[u32], cursor: u32) -> Result<Split, Error> {
    if frame_count == 0 || frame_count > MAX_FRAMES || cursor >= frame_count {
        return Err(Error::Invalid("LANA horizon"));
    }
    if keys.is_empty() || keys.len() > usize::try_from(frame_count).unwrap_or(usize::MAX) {
        return Err(Error::Invalid("LANA horizon"));
    }
    if keys[0] != 0 {
        return Err(Error::Invalid("LANA horizon"));
    }
    let mut previous = 0u32;
    for (index, &key) in keys.iter().enumerate() {
        if key >= frame_count || (index > 0 && key <= previous) {
            return Err(Error::Invalid("LANA horizon"));
        }
        previous = key;
    }
    let host_index = keys.partition_point(|key| *key <= cursor) - 1;
    let host_end = keys.get(host_index + 1).copied().unwrap_or(frame_count);
    let mut horizon = Vec::new();
    horizon
        .try_reserve_exact(keys.len() - host_index - 1)
        .map_err(|_| Error::Limit("LANA horizon"))?;
    for index in (host_index + 1)..keys.len() {
        let key = keys[index];
        let end = keys.get(index + 1).copied().unwrap_or(frame_count);
        horizon.push(Segment { key, end });
    }
    let split = Split {
        cursor,
        host: Segment {
            key: keys[host_index],
            end: host_end,
        },
        horizon,
    };
    if !split.disjoint() {
        return Err(Error::Invalid("LANA horizon"));
    }
    Ok(split)
}

/// Decode one segment from its key.
///
/// [`vvf_container::coded::decode_samples_range`] reports the key it started
/// from and every frame it walked, including frames before the requested
/// start. This accepts the walk only when that key is the segment key and
/// the walked count is the segment length.
pub fn walk(bytes: &[u8], segment: Segment) -> Result<Walk, Error> {
    if segment.frames() == 0 || segment.end > MAX_FRAMES {
        return Err(Error::Invalid("LANA horizon"));
    }
    let mut emitted = 0u32;
    let stats = vvf_container::coded::decode_samples_range(
        bytes,
        segment.key,
        segment.end,
        &Limits::default(),
        |tick, frame| {
            if tick < segment.key || tick >= segment.end {
                return Err(vvf_core::Error::Invalid("LANA horizon"));
            }
            let _ = frame.first().copied();
            emitted = emitted.saturating_add(1);
            Ok(())
        },
    )
    .map_err(from_core)?;
    if stats.key != segment.key
        || stats.decoded_frames != segment.frames()
        || emitted != segment.frames()
    {
        return Err(Error::Invalid("LANA horizon"));
    }
    Ok(Walk {
        key: stats.key,
        decoded_frames: stats.decoded_frames,
        emitted,
    })
}

fn from_core(error: vvf_core::Error) -> Error {
    match error {
        vvf_core::Error::Limit(_) => Error::Limit("LANA horizon"),
        vvf_core::Error::Invalid(_) | vvf_core::Error::Unsupported(_) | vvf_core::Error::Io(_) => {
            Error::Invalid("LANA horizon")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_container::coded::{decode_samples_range, key_frames, KeyPolicy, SamplesEncoder};
    use vvf_core::Rgb;

    const FILL: Rgb = [12, 34, 56];

    fn keyed_window(interval: u32) -> Vec<u8> {
        let mut encoder = SamplesEncoder::new(
            4,
            4,
            1,
            24,
            KeyPolicy {
                cuts: false,
                max_interval: Some(interval),
            },
            &Limits::default(),
        )
        .unwrap();
        for _ in 0..8 {
            let frame = vec![FILL; 16];
            encoder.push(&frame).unwrap();
        }
        encoder.finish().unwrap()
    }

    fn colours_are_the_fill(bytes: &[u8], segment: Segment) {
        let mut seen = 0u32;
        decode_samples_range(
            bytes,
            segment.key,
            segment.end,
            &Limits::default(),
            |tick, frame| {
                if tick < segment.key || tick >= segment.end {
                    return Err(vvf_core::Error::Invalid("LANA horizon"));
                }
                if frame.iter().any(|pixel| *pixel != FILL) {
                    return Err(vvf_core::Error::Invalid("LANA horizon"));
                }
                seen = seen.saturating_add(1);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(seen, segment.frames());
    }

    #[test]
    fn the_open_segment_stays_with_the_host() {
        let bytes = keyed_window(4);
        let keys = key_frames(&bytes, &Limits::default()).unwrap().unwrap();
        assert_eq!(keys, vec![0, 4]);
        let early = split(8, &keys, 1).unwrap();
        assert_eq!(early.host, Segment { key: 0, end: 4 });
        assert_eq!(early.horizon, vec![Segment { key: 4, end: 8 }]);
        assert!(early.disjoint());
        assert!(!early.admits());
        let host = walk(&bytes, early.host).unwrap();
        let offered = walk(&bytes, early.horizon[0]).unwrap();
        assert_eq!(host.key, 0);
        assert_eq!(host.decoded_frames, 4);
        assert_eq!(host.emitted, 4);
        assert_eq!(offered.key, 4);
        assert_eq!(offered.decoded_frames, 4);
        assert_eq!(offered.emitted, 4);
        colours_are_the_fill(&bytes, early.host);
        colours_are_the_fill(&bytes, early.horizon[0]);
        let inside = walk(&bytes, Segment { key: 5, end: 8 });
        assert!(matches!(inside, Err(Error::Invalid(_))));
        let entered = split(8, &keys, 4).unwrap();
        assert_eq!(entered.host, Segment { key: 4, end: 8 });
        assert!(entered.horizon.is_empty());
        assert!(split(8, &keys, 7).unwrap().horizon.is_empty());
    }

    #[test]
    fn one_key_has_no_horizon() {
        let mut encoder =
            SamplesEncoder::new(4, 4, 1, 24, KeyPolicy::CUTS, &Limits::default()).unwrap();
        for _ in 0..8 {
            let frame = vec![FILL; 16];
            encoder.push(&frame).unwrap();
        }
        let bytes = encoder.finish().unwrap();
        let keys = key_frames(&bytes, &Limits::default()).unwrap().unwrap();
        assert_eq!(keys, vec![0]);
        let split = split(8, &keys, 7).unwrap();
        assert_eq!(split.host, Segment { key: 0, end: 8 });
        assert!(split.horizon.is_empty());
        assert!(!split.admits());
        let whole = walk(&bytes, split.host).unwrap();
        assert_eq!(whole.decoded_frames, 8);
        assert_eq!(whole.key, 0);
        colours_are_the_fill(&bytes, split.host);
    }

    #[test]
    fn a_key_list_that_does_not_start_at_frame_zero_is_refused() {
        assert!(matches!(split(8, &[1, 4], 1), Err(Error::Invalid(_))));
        assert!(matches!(split(8, &[0, 0], 1), Err(Error::Invalid(_))));
        assert!(matches!(split(8, &[0, 8], 1), Err(Error::Invalid(_))));
        assert!(matches!(split(8, &[], 0), Err(Error::Invalid(_))));
        assert!(matches!(split(8, &[0], 8), Err(Error::Invalid(_))));
        assert!(matches!(split(0, &[0], 0), Err(Error::Invalid(_))));
    }
}
