//! JEV-EXP-001 observation types. No predictions affect encoding.
use vvf_core::Video;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Candidate {
    Programme(usize),
    Replan,
    Samples,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Construction succeeded; this is not an independent exactness proof.
    Constructed,
    ResourceLimited,
    Error,
}

#[derive(Clone, Copy, Debug)]
pub struct CandidateOutcome {
    pub candidate: Candidate,
    /// Inclusive construction time; excludes the observer callback.
    pub elapsed_ns: u64,
    pub bytes: Option<usize>,
    pub status: Status,
}

/// Cheap non-inference control, evaluated before candidate construction.
/// Uses at most 256 adjacent-frame pixel comparisons, with constant memory.
/// This uncalibrated hypothesis is observational and never prunes candidates.
pub fn heuristic(video: &Video) -> Candidate {
    let mut repeated = 0usize;
    let mut tested = 0usize;
    for frames in video.frames.windows(2).take(16) {
        let pixels = frames[0].len().min(frames[1].len());
        for i in (0..pixels).step_by((pixels / 16).max(1)).take(16) {
            repeated += usize::from(frames[0][i] == frames[1][i]);
            tested += 1;
        }
    }
    if tested > 0 && repeated * 2 >= tested {
        Candidate::Programme(0)
    } else {
        Candidate::Samples
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        coded::{encode_coded, encode_coded_observed},
        compile, CompileOptions,
    };
    use vvf_core::{Limits, Scene};

    #[test]
    fn observer_preserves_ties_bytes_and_resource_errors() {
        let limits = Limits::default();
        let video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frames: vec![vec![[42; 3]]; 8],
        };
        let scene = Scene {
            field: compile(&video, &CompileOptions::default(), &limits).unwrap(),
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        };
        let baseline = encode_coded(&scene, Some(&video), &limits).unwrap();
        let mut outcomes = Vec::new();
        let bytes =
            encode_coded_observed(&[&scene], Some(&video), &limits, &mut |o| outcomes.push(o))
                .unwrap();
        assert_eq!(bytes, baseline);
        assert_eq!(outcomes.len(), 3);
        assert_eq!(outcomes[0].candidate, Candidate::Programme(0));
        assert_eq!(outcomes[1].candidate, Candidate::Replan);
        assert_eq!(outcomes[2].candidate, Candidate::Samples);
        assert!(outcomes
            .iter()
            .all(|o| o.status == Status::Constructed && o.bytes.is_some()));
        outcomes.clear();
        let tight = Limits {
            max_output_bytes: 1,
            ..limits
        };
        assert!(
            encode_coded_observed(&[&scene], Some(&video), &tight, &mut |o| outcomes.push(o))
                .is_err()
        );
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].status, Status::ResourceLimited);
        assert_eq!(outcomes[0].bytes, None);
        assert_eq!(heuristic(&video), Candidate::Programme(0));
    }
}
