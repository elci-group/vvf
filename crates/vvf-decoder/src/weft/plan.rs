// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Typed, bounded, single-frame reconstruction. This is not a file format.
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};
use vvf_core::Rgb;

pub const PLAN_VERSION: u32 = 1;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameRef {
    Previous,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instr {
    Fill {
        region: Region,
        rgb: Rgb,
    },
    CopyRect {
        source: FrameRef,
        src: Region,
        dst_x: u32,
        dst_y: u32,
    },
    AddResidual {
        region: Region,
        residual_id: u32,
    },
    Emit {
        frame: u32,
    },
    Release {
        resource: u32,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub commands: Vec<Instr>,
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: u64,
    pub max_commands: usize,
    pub max_work_pixels: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_width: 16_384,
            max_height: 16_384,
            max_pixels: 64 * 1024 * 1024,
            max_commands: 100_000,
            max_work_pixels: 512 * 1024 * 1024,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    UnsupportedVersion(u32),
    ZeroDimensions,
    DimensionLimit,
    PixelLimit,
    CommandLimit,
    WorkLimit,
    OutOfBounds,
    MissingPreviousFrame,
    BadFrameLength,
    MissingResidual(u32),
    BadResidualLength(u32),
    ResidualOverflow,
    EmitOrder,
    ReleasedResource(u32),
    Allocation,
}
impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for PlanError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPlan {
    plan: Plan,
    pixels: usize,
    work_pixels: u64,
}
impl Plan {
    pub fn validate(&self, limits: &Limits) -> Result<ValidatedPlan, PlanError> {
        if self.version != PLAN_VERSION {
            return Err(PlanError::UnsupportedVersion(self.version));
        }
        if self.width == 0 || self.height == 0 {
            return Err(PlanError::ZeroDimensions);
        }
        if self.width > limits.max_width || self.height > limits.max_height {
            return Err(PlanError::DimensionLimit);
        }
        let pixels = u64::from(self.width) * u64::from(self.height);
        if pixels > limits.max_pixels || pixels > isize::MAX as u64 / 3 {
            return Err(PlanError::PixelLimit);
        }
        if self.commands.len() > limits.max_commands {
            return Err(PlanError::CommandLimit);
        }
        let mut work = 0_u64;
        let mut emitted = false;
        let mut released = HashSet::new();
        for command in &self.commands {
            if emitted && !matches!(command, Instr::Release { .. }) {
                return Err(PlanError::EmitOrder);
            }
            let area = match *command {
                Instr::Fill { region, .. } => self.region(region)?,
                Instr::CopyRect {
                    src, dst_x, dst_y, ..
                } => {
                    self.region(Region {
                        x: dst_x,
                        y: dst_y,
                        ..src
                    })?;
                    self.region(src)?
                }
                Instr::AddResidual {
                    region,
                    residual_id,
                } => {
                    if released.contains(&residual_id) {
                        return Err(PlanError::ReleasedResource(residual_id));
                    }
                    self.region(region)?
                }
                Instr::Emit { frame: 0 } => {
                    emitted = true;
                    0
                }
                Instr::Emit { .. } => return Err(PlanError::EmitOrder),
                Instr::Release { resource } => {
                    released.try_reserve(1).map_err(|_| PlanError::Allocation)?;
                    if !released.insert(resource) {
                        return Err(PlanError::ReleasedResource(resource));
                    }
                    0
                }
            };
            work = work
                .checked_add(area)
                .filter(|&n| n <= limits.max_work_pixels)
                .ok_or(PlanError::WorkLimit)?;
        }
        if !emitted {
            return Err(PlanError::EmitOrder);
        }
        let mut commands = Vec::new();
        commands
            .try_reserve_exact(self.commands.len())
            .map_err(|_| PlanError::Allocation)?;
        commands.extend_from_slice(&self.commands);
        Ok(ValidatedPlan {
            plan: Plan {
                version: self.version,
                width: self.width,
                height: self.height,
                commands,
            },
            pixels: pixels as usize,
            work_pixels: work,
        })
    }
    fn region(&self, r: Region) -> Result<u64, PlanError> {
        if r.width == 0
            || r.height == 0
            || r.x.checked_add(r.width).map_or(true, |v| v > self.width)
            || r.y.checked_add(r.height).map_or(true, |v| v > self.height)
        {
            return Err(PlanError::OutOfBounds);
        }
        Ok(u64::from(r.width) * u64::from(r.height))
    }
}
impl ValidatedPlan {
    pub fn width(&self) -> u32 {
        self.plan.width
    }
    pub fn height(&self) -> u32 {
        self.plan.height
    }
    pub fn work_pixels(&self) -> u64 {
        self.work_pixels
    }
    pub fn dump(&self) -> String {
        let p = &self.plan;
        let mut s = format!("weft {}\ncanvas {} {}\n", p.version, p.width, p.height);
        for c in &p.commands {
            let _ = match *c {
                Instr::Fill { region: r, rgb } => writeln!(
                    s,
                    "fill {} {} {} {} #{:02x}{:02x}{:02x}",
                    r.x, r.y, r.width, r.height, rgb[0], rgb[1], rgb[2]
                ),
                Instr::CopyRect {
                    source: FrameRef::Previous,
                    src: r,
                    dst_x,
                    dst_y,
                } => writeln!(
                    s,
                    "copy_rect prev {} {} {} {} {dst_x} {dst_y}",
                    r.x, r.y, r.width, r.height
                ),
                Instr::AddResidual {
                    region: r,
                    residual_id,
                } => writeln!(
                    s,
                    "apply_residual {} {} {} {} {residual_id}",
                    r.x, r.y, r.width, r.height
                ),
                Instr::Emit { frame } => writeln!(s, "emit {frame}"),
                Instr::Release { resource } => writeln!(s, "release {resource}"),
            };
        }
        s
    }
    pub fn execute_into(
        &self,
        canvas: &mut [Rgb],
        previous: Option<&[Rgb]>,
        residuals: &HashMap<u32, &[[i16; 3]]>,
    ) -> Result<Vec<u32>, PlanError> {
        let mut emitted = Vec::new();
        emitted
            .try_reserve_exact(1)
            .map_err(|_| PlanError::Allocation)?;
        self.execute_frame_into(canvas, previous, residuals)?;
        emitted.push(0);
        Ok(emitted)
    }
    /// Run the validated single-frame plan without an output allocation.
    /// Canvas starts initialized. Do not publish it if any operation fails.
    pub fn execute_frame_into(
        &self,
        canvas: &mut [Rgb],
        previous: Option<&[Rgb]>,
        residuals: &HashMap<u32, &[[i16; 3]]>,
    ) -> Result<(), PlanError> {
        if canvas.len() != self.pixels {
            return Err(PlanError::BadFrameLength);
        }
        let stride = self.plan.width as usize;
        for c in &self.plan.commands {
            match *c {
                Instr::Fill { region, rgb } => {
                    for row in rows(region, stride) {
                        canvas[row].fill(rgb);
                    }
                }
                Instr::CopyRect {
                    source: FrameRef::Previous,
                    src,
                    dst_x,
                    dst_y,
                } => {
                    let prev = previous.ok_or(PlanError::MissingPreviousFrame)?;
                    if prev.len() != self.pixels {
                        return Err(PlanError::BadFrameLength);
                    }
                    for (dst, src) in rows(
                        Region {
                            x: dst_x,
                            y: dst_y,
                            ..src
                        },
                        stride,
                    )
                    .zip(rows(src, stride))
                    {
                        canvas[dst].copy_from_slice(&prev[src]);
                    }
                }
                Instr::AddResidual {
                    region,
                    residual_id,
                } => {
                    let residual = residuals
                        .get(&residual_id)
                        .ok_or(PlanError::MissingResidual(residual_id))?;
                    if residual.len() != region.width as usize * region.height as usize {
                        return Err(PlanError::BadResidualLength(residual_id));
                    }
                    for (pixel, delta) in rows(region, stride).flatten().zip(*residual) {
                        let mut value = canvas[pixel];
                        for ch in 0..3 {
                            value[ch] = u8::try_from(i32::from(value[ch]) + i32::from(delta[ch]))
                                .map_err(|_| PlanError::ResidualOverflow)?;
                        }
                        canvas[pixel] = value;
                    }
                }
                Instr::Emit { .. } | Instr::Release { .. } => {}
            }
        }
        Ok(())
    }
}
fn rows(r: Region, stride: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
    (r.y..r.y + r.height).map(move |y| {
        let start = y as usize * stride + r.x as usize;
        start..start + r.width as usize
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const FULL: Region = Region {
        x: 0,
        y: 0,
        width: 2,
        height: 1,
    };
    fn plan(commands: Vec<Instr>) -> Plan {
        Plan {
            version: 1,
            width: 2,
            height: 1,
            commands,
        }
    }
    #[test]
    fn exact_fill_copy_and_residual() {
        let one = Region { width: 1, ..FULL };
        let p = plan(vec![
            Instr::Fill {
                region: FULL,
                rgb: [7, 8, 9],
            },
            Instr::CopyRect {
                source: FrameRef::Previous,
                src: one,
                dst_x: 1,
                dst_y: 0,
            },
            Instr::AddResidual {
                region: one,
                residual_id: 0,
            },
            Instr::Emit { frame: 0 },
            Instr::Release { resource: 0 },
        ])
        .validate(&Limits::default())
        .unwrap();
        let mut out = [[0; 3]; 2];
        let prev = [[2, 3, 4], [5, 6, 7]];
        assert_eq!(
            p.execute_into(
                &mut out,
                Some(&prev),
                &HashMap::from([(0, &[[1, -2, 3]][..])])
            )
            .unwrap(),
            vec![0]
        );
        assert_eq!(out, [[8, 6, 12], [2, 3, 4]]);
        assert_eq!(
            p.execute_frame_into(
                &mut out,
                Some(&prev),
                &HashMap::from([(0, &[[255, 0, 0]][..])])
            ),
            Err(PlanError::ResidualOverflow)
        );
    }
    #[test]
    fn checks_budget_lifetimes_and_terminal_emit() {
        let d = Limits::default();
        let emit = Instr::Emit { frame: 0 };
        let fill = Instr::Fill {
            region: FULL,
            rgb: [0; 3],
        };
        let residual = Instr::AddResidual {
            region: FULL,
            residual_id: 0,
        };
        assert_eq!(
            plan(vec![fill, emit]).validate(&Limits {
                max_work_pixels: 1,
                ..d
            }),
            Err(PlanError::WorkLimit)
        );
        assert_eq!(
            plan(vec![Instr::Release { resource: 0 }, residual, emit]).validate(&d),
            Err(PlanError::ReleasedResource(0))
        );
        assert_eq!(
            plan(vec![emit, fill]).validate(&d),
            Err(PlanError::EmitOrder)
        );
    }
}
