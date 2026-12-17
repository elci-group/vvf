use vvf_container::{encode_scene, EncodeOptions};
use vvf_core::{Gate, GateKind, Limits, Programme, Scene};
use vvf_ps4::{Budget, Host, Ps4Decoder};
fn main() {
    let mut pixels = vec![];
    for y in 0..90i32 {
        for x in 0..160i32 {
            let mark = [30, 65]
                .iter()
                .any(|&p| ((x - p - 16).abs() * 2 - (60 - y)).abs() < 6 && (30..=60).contains(&y))
                || (104..=129).contains(&x)
                    && ((30..36).contains(&y)
                        || ((43..49).contains(&y) && x < 124)
                        || (x < 110 && (30..61).contains(&y)));
            let a = if mark {
                [245, 255, 253]
            } else {
                [10, 18 + y as u8 / 2, 45 + x as u8 / 2]
            };
            let b = if mark {
                [82, 255, 215]
            } else {
                [30 + x as u8 / 2, 16, 75 + y as u8]
            };
            pixels.push(vec![
                Gate {
                    start: 0,
                    end: 60,
                    reference: a,
                    kind: GateKind::Linear { end: b },
                },
                Gate {
                    start: 60,
                    end: 120,
                    reference: b,
                    kind: GateKind::Linear { end: a },
                },
            ]);
        }
    }
    let scene = Scene {
        field: Programme {
            width: 160,
            height: 90,
            timebase_num: 1,
            timebase_den: 30,
            frame_count: 120,
            pixels,
        },
        modulation: None,
        gain: None,
        regional_gain: None,
        motion: vec![],
    };
    let bytes = encode_scene(
        &scene,
        &EncodeOptions {
            shared_functions: false,
            subspacing: false,
            regions: false,
            dcss: false,
            null_classing: false,
        },
        &Limits::default(),
    )
    .unwrap();
    let host = Host::base();
    let mut d = Ps4Decoder::open_bytes(
        bytes.clone(),
        host,
        Budget::new(&host, 512 << 20, 1, 1).unwrap(),
    )
    .unwrap();
    for i in 0..120 {
        assert_eq!(d.frame(i).unwrap().width(), 160);
    }
    std::fs::write("target/demo.vvf", bytes).unwrap();

    use vvf_container::audio::{self, Audio, Format};
    let mut samples = Vec::new();
    for note in [261.63, 329.63, 392., 493.88, 440., 392., 329.63, 261.63] {
        for i in 0..24000 {
            let t = i as f64 / 48000.;
            let wave = (std::f64::consts::TAU * note * t).sin();
            samples.push((wave * 5000. * (t * 100.).min(1.) * (1. - 2. * t).powi(2)) as i32);
        }
    }
    let track = Audio {
        rate: 48000,
        channels: 1,
        format: Format::I32,
        samples,
    };
    let encoded = audio::encode(&track, Default::default(), Default::default()).unwrap();
    std::fs::write("target/chime.vvfa", encoded).unwrap();
}
