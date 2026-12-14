use crate::protocol::*;
use vvf_core::{Error, Rgb};

pub fn execute(
    task: &Task,
    candidate: &Candidate,
    base: Option<&[Rgb]>,
) -> Result<Vec<Rgb>, Error> {
    let n = task.pixels()?;
    if candidate.task_id != task.id
        || candidate.width != task.width
        || candidate.height != task.height
        || candidate.frames != task.frames
    {
        return Err(Error::Invalid("GBR response binding"));
    }
    match &candidate.result {
        Representation::R0 { pixels } => {
            if pixels.len() != n {
                return Err(Error::Invalid("GBR incomplete R0"));
            }
            Ok(pixels.clone())
        }
        Representation::R1 { instructions } => {
            if instructions.len() > MAX_INSTRUCTIONS {
                return Err(Error::Limit("GBR instructions"));
            }
            let mut out = Vec::with_capacity(n);
            for instruction in instructions {
                let count = match instruction {
                    Instruction::Span { count, .. }
                    | Instruction::Ramp { count, .. }
                    | Instruction::Copy { count, .. } => *count,
                };
                if count == 0 || count > n - out.len() {
                    return Err(Error::Limit("GBR output bound"));
                }
                match instruction {
                    Instruction::Span { rgb, .. } => out.resize(out.len() + count, *rgb),
                    Instruction::Ramp { first, step, .. } => {
                        for i in 0..count {
                            let mut rgb = [0; 3];
                            for c in 0..3 {
                                let v = i64::from(first[c]) + i as i64 * i64::from(step[c]);
                                rgb[c] = u8::try_from(v)
                                    .map_err(|_| Error::Invalid("GBR ramp range"))?;
                            }
                            out.push(rgb);
                        }
                    }
                    Instruction::Copy { start, .. } => {
                        let end = start
                            .checked_add(count)
                            .ok_or(Error::Limit("GBR copy overflow"))?;
                        if end > out.len() {
                            return Err(Error::Invalid("GBR forward copy"));
                        }
                        out.extend_from_within(*start..end);
                    }
                }
            }
            if out.len() != n {
                return Err(Error::Invalid("GBR incomplete R1"));
            }
            Ok(out)
        }
        Representation::R3 { corrections } => {
            let base = base.ok_or(Error::Invalid("GBR missing independent base"))?;
            if base.len() != n || corrections.len() > MAX_INSTRUCTIONS {
                return Err(Error::Limit("GBR correction bounds"));
            }
            let mut out = base.to_vec();
            let mut previous = None;
            for correction in corrections {
                if correction.index >= n || previous.is_some_and(|p| p >= correction.index) {
                    return Err(Error::Invalid("GBR corrections must be sorted and unique"));
                }
                previous = Some(correction.index);
                for (channel, delta) in out[correction.index].iter_mut().zip(correction.delta) {
                    let v = i32::from(*channel) + i32::from(delta);
                    *channel =
                        u8::try_from(v).map_err(|_| Error::Invalid("GBR correction range"))?;
                }
            }
            Ok(out)
        }
    }
}
