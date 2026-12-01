use vvf_container::{
    coded::{encode_programme, encode_smallest, programme_costs},
    parse_scene, EncodeOptions,
};
use vvf_core::{
    Error, GainCurve, GainGroup, Gate, GateKind, Limits, Programme, RegionalGain, Scene,
};
use vvf_decoder::Decoder;
#[test]
fn programme_only_coding_never_discards_regional_transforms() {
    let limits = Limits::default();
    let scene = Scene {
        field: Programme {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 2,
            pixels: vec![vec![Gate {
                start: 0,
                end: 2,
                reference: [20, 30, 40],
                kind: GateKind::Constant,
            }]],
        },
        modulation: None,
        motion: vec![],
        gain: None,
        regional_gain: Some(RegionalGain {
            default: GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [256; 3]), (1, [512; 3])],
                },
                offset: None,
            },
            regions: vec![],
        }),
    };
    scene.validate(&limits).unwrap();
    assert!(!scene.is_field_only());
    assert!(matches!(
        encode_programme(&scene, &limits),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        programme_costs(&scene, &limits),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        vvf_compiler::property_video::encode_property_candidate(&scene, &limits),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        vvf_compiler::hdls::compile_hybrid(&scene, &limits, usize::MAX),
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        vvf_compiler::hdls_scoped::compile_scoped(
            &scene,
            &limits,
            usize::MAX,
            vvf_compiler::hdls_scoped::ScopePolicy::default()
        ),
        Err(Error::Unsupported(_))
    ));
    let reference = Decoder::new_scene(scene.clone(), limits)
        .unwrap()
        .decode_sequence(0, 2)
        .unwrap();
    assert_eq!(reference.frames[1], vec![[40, 60, 80]]);
    for bytes in [
        vvf_container::encode_zonal_scene(&scene, &EncodeOptions::default(), &limits)
            .unwrap(),
        encode_smallest(&scene, None, &EncodeOptions::default(), &limits).unwrap(),
        encode_smallest(&scene, Some(&reference), &EncodeOptions::default(), &limits).unwrap(),
        vvf_compiler::coded::encode_coded(&scene, None, &limits).unwrap(),
        vvf_compiler::coded::encode_coded(&scene, Some(&reference), &limits).unwrap(),
    ] {
        let decoded = Decoder::new_scene(parse_scene(&bytes, &limits).unwrap(), limits)
            .unwrap()
            .decode_sequence(0, 2)
            .unwrap();
        assert_eq!(decoded.frames, reference.frames);
    }
}
