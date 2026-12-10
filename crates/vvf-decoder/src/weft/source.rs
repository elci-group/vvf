// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Strict, bounded, line-oriented WEFT v1 source parser.

use super::plan::{FrameRef, Instr, Plan, Region, PLAN_VERSION};
use std::fmt;

pub const MAX_SOURCE_BYTES: usize = 1024 * 1024;
pub const MAX_LINE_BYTES: usize = 4096;
pub const MAX_COMMANDS: usize = 100_000;
pub const MAX_CANVAS_DIMENSION: u32 = 16_384;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// One-based line.
    pub line: usize,
    /// One-based UTF-8 byte column.
    pub column: usize,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}
impl std::error::Error for Diagnostic {}

fn diag(line: usize, column: usize, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        line,
        column,
        message: message.into(),
    }
}

type Token<'a> = (usize, &'a str);

struct Statement<'a> {
    line: usize,
    fields: [Token<'a>; 9],
    count: usize,
}
impl<'a> Statement<'a> {
    fn new(code: &'a str, line: usize) -> Self {
        let mut fields = [(0, ""); 9];
        let mut count = 0;
        for (token, slot) in code.split_ascii_whitespace().zip(&mut fields) {
            *slot = (token.as_ptr() as usize - code.as_ptr() as usize + 1, token);
            count += 1;
        }
        Self {
            line,
            fields,
            count,
        }
    }

    fn at(&self, index: usize, message: impl Into<String>) -> Diagnostic {
        diag(self.line, self.fields[index].0, message)
    }

    fn arity(&self, expected: usize, usage: &str) -> Result<(), Diagnostic> {
        if self.count == expected {
            return Ok(());
        }
        let column = if self.count > expected {
            self.fields[expected].0
        } else {
            let (start, last) = self.fields[self.count - 1];
            start + last.len()
        };
        Err(diag(self.line, column, format!("expected `{usage}`")))
    }

    fn number(&self, index: usize, label: &str) -> Result<u32, Diagnostic> {
        let token = self.fields[index].1;
        let invalid = || self.at(index, format!("{label} must be an unsigned 32-bit integer"));
        if !token.bytes().all(|ch| ch.is_ascii_digit()) {
            return Err(invalid());
        }
        token.parse().map_err(|_| invalid())
    }

    fn region(&self, start: usize) -> Result<Region, Diagnostic> {
        Ok(Region {
            x: self.number(start, "x")?,
            y: self.number(start + 1, "y")?,
            width: self.number(start + 2, "width")?,
            height: self.number(start + 3, "height")?,
        })
    }

    fn parse_command(&self) -> Result<Instr, Diagnostic> {
        match self.fields[0].1 {
            "fill" => {
                self.arity(6, "fill X Y WIDTH HEIGHT #RRGGBB")?;
                let region = self.region(1)?;
                let token = self.fields[5].1;
                let bytes = token.as_bytes();
                if bytes.len() != 7
                    || bytes[0] != b'#'
                    || !bytes[1..].iter().all(u8::is_ascii_hexdigit)
                {
                    return Err(self.at(5, "colour must be `#RRGGBB`"));
                }
                let rgb = [1, 3, 5].map(|i| {
                    // Validated ASCII hexadecimal and fixed width above.
                    u8::from_str_radix(&token[i..i + 2], 16).unwrap()
                });
                Ok(Instr::Fill { region, rgb })
            }
            "copy_rect" => {
                self.arity(8, "copy_rect prev SRC_X SRC_Y WIDTH HEIGHT DST_X DST_Y")?;
                if self.fields[1].1 != "prev" {
                    return Err(self.at(1, "only `prev` is a supported copy source"));
                }
                Ok(Instr::CopyRect {
                    source: FrameRef::Previous,
                    src: self.region(2)?,
                    dst_x: self.number(6, "destination x")?,
                    dst_y: self.number(7, "destination y")?,
                })
            }
            "apply_residual" => {
                self.arity(6, "apply_residual X Y WIDTH HEIGHT RESIDUAL_ID")?;
                Ok(Instr::AddResidual {
                    region: self.region(1)?,
                    residual_id: self.number(5, "residual id")?,
                })
            }
            "emit" => {
                self.arity(2, "emit FRAME")?;
                Ok(Instr::Emit {
                    frame: self.number(1, "frame")?,
                })
            }
            "release" => {
                self.arity(2, "release RESOURCE_ID")?;
                Ok(Instr::Release {
                    resource: self.number(1, "resource id")?,
                })
            }
            op => Err(self.at(0, format!("unknown statement `{op}`"))),
        }
    }
}

/// Parse text into the shared reconstruction-plan IR. Call `Plan::validate`
/// before execution. Source uses one statement per line, with ASCII whitespace
/// separating operands and an optional `//` line comment.
///
/// ```text
/// weft 1
/// canvas WIDTH HEIGHT
/// fill X Y WIDTH HEIGHT #RRGGBB
/// copy_rect prev SRC_X SRC_Y WIDTH HEIGHT DST_X DST_Y
/// apply_residual X Y WIDTH HEIGHT RESIDUAL_ID
/// emit FRAME
/// release RESOURCE_ID
/// ```
pub fn parse_source(source: &str) -> Result<Plan, Diagnostic> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(diag(1, 1, "source exceeds 1048576 byte limit"));
    }
    let mut version = None;
    let mut canvas = None;
    let mut commands = Vec::new();
    let mut eof = 1;
    for (index, raw) in source.lines().enumerate() {
        let line = index + 1;
        eof = line + 1;
        if raw.len() > MAX_LINE_BYTES {
            return Err(diag(
                line,
                MAX_LINE_BYTES + 1,
                "line exceeds 4096 byte limit",
            ));
        }
        let (code, _) = raw.split_once("//").unwrap_or((raw, ""));
        let s = Statement::new(code, line);
        if s.count == 0 {
            continue;
        }
        if version.is_none() {
            if s.fields[0].1 != "weft" {
                return Err(s.at(0, "expected `weft 1` declaration"));
            }
            s.arity(2, "weft 1")?;
            let v = s.number(1, "version")?;
            if v != PLAN_VERSION {
                return Err(s.at(1, "unsupported WEFT version (supported: 1)"));
            }
            version = Some(v);
        } else if canvas.is_none() {
            if s.fields[0].1 != "canvas" {
                return Err(s.at(0, "expected `canvas WIDTH HEIGHT` declaration"));
            }
            s.arity(3, "canvas WIDTH HEIGHT")?;
            let w = s.number(1, "canvas width")?;
            let h = s.number(2, "canvas height")?;
            for (index, value) in [(1, w), (2, h)] {
                if value == 0 {
                    return Err(s.at(index, "canvas dimensions must be non-zero"));
                }
                if value > MAX_CANVAS_DIMENSION {
                    return Err(s.at(index, "canvas dimensions exceed 16384 pixel limit"));
                }
            }
            canvas = Some((w, h));
        } else {
            if commands.len() >= MAX_COMMANDS {
                return Err(s.at(0, "command count exceeds 100000 limit"));
            }
            let command = s.parse_command()?;
            commands
                .try_reserve(1)
                .map_err(|_| s.at(0, "cannot allocate commands"))?;
            commands.push(command);
        }
    }
    let version = version.ok_or_else(|| diag(eof, 1, "missing `weft 1` declaration"))?;
    let (width, height) =
        canvas.ok_or_else(|| diag(eof, 1, "missing `canvas WIDTH HEIGHT` declaration"))?;
    Ok(Plan {
        version,
        width,
        height,
        commands,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_v1_operations_deterministically() {
        let text = "// fixture\r\nweft 1\r\ncanvas 16 9\nfill 0 0 16 9 #1a2Bff\ncopy_rect prev 0 0 2 3 4 5\napply_residual 1 2 3 4 7\nemit 0\nrelease 7 // comment\n";
        let a = parse_source(text).unwrap();
        assert_eq!(a, parse_source(text).unwrap());
        assert_eq!(
            (a.version, a.width, a.height, a.commands.len()),
            (1, 16, 9, 5)
        );
        assert!(matches!(
            a.commands[0],
            Instr::Fill {
                rgb: [26, 43, 255],
                ..
            }
        ));
        assert!(matches!(
            a.commands[1],
            Instr::CopyRect {
                source: FrameRef::Previous,
                ..
            }
        ));
        assert!(matches!(
            a.commands[2],
            Instr::AddResidual { residual_id: 7, .. }
        ));
        assert_eq!(a.commands[3], Instr::Emit { frame: 0 });
        assert_eq!(a.commands[4], Instr::Release { resource: 7 });
        let dump = a
            .validate(&super::super::plan::Limits::default())
            .unwrap()
            .dump();
        assert_eq!(parse_source(&dump).unwrap(), a);
    }

    #[test]
    fn diagnostics_are_positioned_and_reject_malformed_input() {
        let err = parse_source("weft 1\ncanvas 2 2\nfill 0 0 x 2 #000000\n").unwrap_err();
        assert_eq!((err.line, err.column), (3, 10));
        for (source, reason) in [
            ("weft 2\n", "unsupported"),
            ("weft 1 extra\n", "expected"),
            ("weft 1\ncanvas 1 1\nwat\n", "unknown"),
            ("weft 1\ncanvas 1 1\nfill 0 0 1 1 #éabcd\n", "#RRGGBB"),
        ] {
            assert!(parse_source(source).unwrap_err().message.contains(reason));
        }
    }

    #[test]
    fn enforces_source_line_and_canvas_bounds() {
        assert!(parse_source(&"x".repeat(MAX_SOURCE_BYTES + 1))
            .unwrap_err()
            .message
            .contains("source exceeds"));
        assert!(parse_source(&"x".repeat(MAX_LINE_BYTES + 1))
            .unwrap_err()
            .message
            .contains("line exceeds"));
        assert!(parse_source("weft 1\ncanvas 0 2\n")
            .unwrap_err()
            .message
            .contains("non-zero"));
        assert!(parse_source("weft 1\ncanvas 20000 2\n")
            .unwrap_err()
            .message
            .contains("limit"));
        let commands = "emit 0\n".repeat(MAX_COMMANDS + 1);
        let err = parse_source(&format!("weft 1\ncanvas 1 1\n{commands}")).unwrap_err();
        assert_eq!((err.line, err.column), (MAX_COMMANDS + 3, 1));
        assert!(err.message.contains("command count exceeds"));
    }
}
