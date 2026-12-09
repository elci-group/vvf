// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Stress patterns and the resolution matrix from TDQB-1 §6.
//!
//! The fixed-resolution totals are the directive's corpus, not a run.
//! `executed_subset` is the clip list this harness actually encodes.

use vvf_core::{Rgb, Video};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    Noise,
    Alternating,
    Ramp,
    Cut,
    Freeze,
    Flash,
    Moving,
    Saturation,
}

impl Pattern {
    pub fn name(self) -> &'static str {
        match self {
            Self::Noise => "noise",
            Self::Alternating => "alternating",
            Self::Ramp => "ramp",
            Self::Cut => "cut",
            Self::Freeze => "freeze",
            Self::Flash => "flash",
            Self::Moving => "moving",
            Self::Saturation => "saturation",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MatrixRow {
    pub label: &'static str,
    pub width: u64,
    pub height: u64,
    pub clips: u64,
    pub frames: u64,
}

/// Fixed-resolution rows. Irregular dimensions and the long-duration row have
/// no single pixel count in the directive, so they are not in this sum.
pub fn fixed_resolution_matrix() -> &'static [MatrixRow] {
    &[
        MatrixRow {
            label: "64x64",
            width: 64,
            height: 64,
            clips: 100,
            frames: 1_024,
        },
        MatrixRow {
            label: "240x135",
            width: 240,
            height: 135,
            clips: 50,
            frames: 1_440,
        },
        MatrixRow {
            label: "640x480",
            width: 640,
            height: 480,
            clips: 30,
            frames: 600,
        },
        MatrixRow {
            label: "1280x720",
            width: 1280,
            height: 720,
            clips: 20,
            frames: 360,
        },
        MatrixRow {
            label: "1920x1080",
            width: 1920,
            height: 1080,
            clips: 20,
            frames: 360,
        },
        MatrixRow {
            label: "1440x1920",
            width: 1440,
            height: 1920,
            clips: 10,
            frames: 374,
        },
        MatrixRow {
            label: "3840x2160",
            width: 3840,
            height: 2160,
            clips: 10,
            frames: 360,
        },
    ]
}

pub fn fixed_resolution_channel_samples() -> u128 {
    fixed_resolution_matrix().iter().fold(0u128, |sum, row| {
        sum + row.clips as u128 * row.frames as u128 * row.width as u128 * row.height as u128 * 3
    })
}

#[derive(Clone, Copy, Debug)]
pub struct ExecutedClip {
    pub name: &'static str,
    pub pattern: Pattern,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
}

/// Small enough to compile under the default planner repeatedly.
/// This is a smoke corpus, not the §6 matrix.
pub fn executed_subset() -> &'static [ExecutedClip] {
    &[
        ExecutedClip {
            name: "noise",
            pattern: Pattern::Noise,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "alternating",
            pattern: Pattern::Alternating,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "ramp",
            pattern: Pattern::Ramp,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "cut",
            pattern: Pattern::Cut,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "freeze",
            pattern: Pattern::Freeze,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "flash",
            pattern: Pattern::Flash,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "moving",
            pattern: Pattern::Moving,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "saturation",
            pattern: Pattern::Saturation,
            width: 16,
            height: 12,
            frames: 8,
        },
        ExecutedClip {
            name: "odd-noise",
            pattern: Pattern::Noise,
            width: 15,
            height: 9,
            frames: 8,
        },
    ]
}

pub fn executed_channel_samples() -> u64 {
    executed_subset().iter().fold(0u64, |sum, clip| {
        sum + u64::from(clip.width) * u64::from(clip.height) * u64::from(clip.frames) * 3
    })
}

pub fn clip(pattern: Pattern, width: u32, height: u32, frames: u32) -> Video {
    let mut video_frames = Vec::with_capacity(frames as usize);
    let frozen = pattern == Pattern::Freeze;
    for t in 0..frames {
        let tick = if frozen { 0 } else { t };
        let mut frame = Vec::with_capacity((width as usize) * (height as usize));
        for y in 0..height {
            for x in 0..width {
                frame.push(sample(pattern, x, y, tick, frames, width));
            }
        }
        video_frames.push(frame);
    }
    Video {
        width,
        height,
        timebase_num: 1,
        timebase_den: 24,
        frames: video_frames,
    }
}

fn sample(pattern: Pattern, x: u32, y: u32, t: u32, frames: u32, width: u32) -> Rgb {
    match pattern {
        Pattern::Noise | Pattern::Freeze => noise(t, y, x),
        Pattern::Alternating => {
            if (x + y + t) % 2 == 0 {
                [0, 0, 0]
            } else {
                [255, 255, 255]
            }
        }
        Pattern::Ramp => {
            let denom = frames.saturating_sub(1).max(1);
            let value = ((t * 255) / denom) as u8;
            [value, (x % 256) as u8, (y % 256) as u8]
        }
        Pattern::Cut => {
            if t < frames / 2 {
                [10, 20, 30]
            } else {
                [200, 40, 80]
            }
        }
        Pattern::Flash => {
            if t % 2 == 0 {
                [8, 16, 24]
            } else {
                [255, 255, 255]
            }
        }
        Pattern::Moving => {
            let span = width.saturating_sub(1).max(1);
            if y == 0 && x == t % span {
                [240, 200, 20]
            } else {
                [12, 18, 24]
            }
        }
        Pattern::Saturation => match (x + y) % 3 {
            0 => [0, 255, (t % 256) as u8],
            1 => [255, 0, 255],
            _ => [128, 255, 0],
        },
    }
}

/// Same integer mixer as `vvf_verify::synthetic("noise")`.
fn noise(t: u32, y: u32, x: u32) -> Rgb {
    let mixed = t
        .wrapping_mul(192)
        .wrapping_add(y.wrapping_mul(16))
        .wrapping_add(x)
        .wrapping_mul(747_796_405)
        .wrapping_add(2_891_336_453);
    let folded = ((mixed >> ((mixed >> 28) + 4)) ^ mixed).wrapping_mul(277_803_737);
    let folded = (folded >> 22) ^ folded;
    [folded as u8, (folded >> 8) as u8, (folded >> 16) as u8]
}
