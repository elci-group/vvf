#![cfg(feature = "mesut")]
use vvf_core::{
    Error, GainCurve, Gate, GateKind, Limits, Modulation, ModulationCurve, MotionCache, Programme,
    Scene,
};
use vvf_decoder::Decoder;

fn decoder() -> Decoder {
    let scene = Scene {
        field: Programme {
            width: 96,
            height: 32,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 8,
            pixels: (0..3072)
                .map(|_| {
                    vec![Gate {
                        start: 0,
                        end: 8,
                        reference: [30; 3],
                        kind: GateKind::Linear { end: [50; 3] },
                    }]
                })
                .collect(),
        },
        gain: Some(GainCurve {
            knots: vec![(0, [256; 3]), (7, [300; 3])],
        }),
        modulation: Some(Modulation {
            curves: vec![
                ModulationCurve {
                    parent: None,
                    knots: vec![(0, [0; 3]), (7, [7; 3])],
                },
                ModulationCurve {
                    parent: Some(0),
                    knots: vec![(0, [0; 3]), (7, [-3; 3])],
                },
            ],
            assignments: vec![1; 3072],
        }),
        motion: vec![MotionCache {
            cache_id: 0,
            width: 2,
            height: 2,
            pixels: vec![[200; 3]; 4],
            mask: vec![true; 4],
            start_tick: 0,
            end_tick: 8,
            positions: (0..8).map(|tick| (tick, 5)).collect(),
            priority: 0,
        }],
    };
    Decoder::new_scene(scene, Limits::default()).unwrap()
}

#[test]
fn streaming_and_parallel_sequences_preserve_resolved_resources_and_order() {
    let decoder = decoder();
    assert!(std::ptr::eq(decoder.scene(), decoder.clone().scene()));
    let expected: Vec<_> = (0..8)
        .map(|tick| decoder.decode_frame(tick).unwrap())
        .collect();
    assert_eq!(decoder.decode_sequence(0, 8).unwrap().frames, expected);
    let mut next = 0;
    decoder
        .decode_sequence_to_sink(0, 8, |tick, frame| {
            assert_eq!(tick, next);
            assert_eq!(frame, expected[tick as usize]);
            next += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(next, 8);
    let output = decoder.decode_sequence_to_writer(0, 8, Vec::new()).unwrap();
    assert_eq!(
        output,
        expected.into_iter().flatten().flatten().collect::<Vec<_>>()
    );
}

#[test]
fn sink_failure_stops_further_waves_and_cancellation_rejects_work() {
    let decoder = decoder();
    let mut received = 0;
    let result = decoder.decode_sequence_to_sink(0, 8, |_, _| {
        received += 1;
        Err(Error::Io("slow store failed".into()))
    });
    assert_eq!(result, Err(Error::Io("slow store failed".into())));
    assert_eq!(received, 1);
    assert!(decoder.decode_sequence(0, 8).is_ok());
    let token = vvf_execution::CancellationToken::new();
    token.cancel();
    assert!(matches!(
        decoder.with_cancellation(token).decode_sequence(0, 8),
        Err(Error::Limit(_))
    ));
}
