//! Deterministic planner for the periodic fixture `[x mod 256, y mod 256, 255 - (x mod 256)]`.
//!
//! Power-of-two frames at the origin reproduce the GBR-003 baseline programmes.
//! Other sizes use a remainder copy. A tile is its own programme: a monolithic
//! copy may read pixels that belong to a different tile, so tiles are not a
//! split of one instruction stream.

use crate::protocol::{Candidate, Instruction, Representation};
use vvf_core::Rgb;

pub const PERIOD: usize = 256;

pub fn rgb(x: usize, y: usize) -> Rgb {
    let red = (x % PERIOD) as u8;
    [red, (y % PERIOD) as u8, 255 - red]
}

pub fn programme(width: usize, height: usize) -> Vec<Instruction> {
    programme_at(0, 0, width, height)
}

pub fn programme_at(x0: usize, y0: usize, width: usize, height: usize) -> Vec<Instruction> {
    assert!(width > 0 && height > 0, "empty periodic programme");
    let mut instructions = Vec::new();
    let base_rows = PERIOD.min(height);
    for local_y in 0..base_rows {
        push_row(&mut instructions, local_y * width, x0, y0 + local_y, width);
    }
    for local_y in base_rows..height {
        instructions.push(Instruction::Copy {
            start: (local_y % PERIOD) * width,
            count: width,
        });
    }
    instructions
}

pub fn candidate(width: u32, height: u32) -> Candidate {
    Candidate {
        task_id: format!("periodic-{width}x{height}-f1"),
        width,
        height,
        frames: 1,
        result: Representation::R1 {
            instructions: programme(width as usize, height as usize),
        },
    }
}

/// First mismatched absolute pixel, if any. `pixels` is row-major from (0, 0).
pub fn mismatch(pixels: &[Rgb], width: usize) -> Option<(usize, usize)> {
    pixels.iter().enumerate().find_map(|(index, pixel)| {
        let y = index / width;
        let x = index % width;
        (*pixel != rgb(x, y)).then_some((x, y))
    })
}

fn push_row(
    instructions: &mut Vec<Instruction>,
    row_start: usize,
    x0: usize,
    y: usize,
    width: usize,
) {
    let green = (y % PERIOD) as u8;
    let mut filled = 0usize;
    while filled < width {
        let phase = (x0 + filled) % PERIOD;
        if phase == 0 {
            let run = PERIOD.min(width - filled);
            instructions.push(Instruction::Ramp {
                count: run,
                first: [0, green, 255],
                step: [1, 0, -1],
            });
            filled += run;
            if run == PERIOD {
                let aligned_at = filled - PERIOD;
                let mut region = PERIOD;
                while filled + region <= width {
                    instructions.push(Instruction::Copy {
                        start: row_start + aligned_at,
                        count: region,
                    });
                    filled += region;
                    region = match region.checked_mul(2) {
                        Some(next) => next,
                        None => break,
                    };
                }
                if filled < width {
                    instructions.push(Instruction::Copy {
                        start: row_start + aligned_at,
                        count: width - filled,
                    });
                    filled = width;
                }
            }
        } else {
            let run = (PERIOD - phase).min(width - filled);
            let red = phase as u8;
            instructions.push(Instruction::Ramp {
                count: run,
                first: [red, green, 255 - red],
                step: [1, 0, -1],
            });
            filled += run;
        }
    }
}
