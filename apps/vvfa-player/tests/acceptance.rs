use super::{
    engine::{self, Command, Scale, Track},
    model::{self, App, Browser, Repeat, ROWS},
    ui::{self, Scenes},
};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use vvf_container::audio::{self, Audio, Format, Options};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "vvfa-player-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn audio(&self) -> (PathBuf, Audio) {
        let path = self.0.join("piano.vvfa");
        let audio = Audio {
            rate: 48000,
            channels: 2,
            format: Format::I32,
            samples: (0..4096).map(|i| (i % 4096) - 2048).collect(),
        };
        let options = Options {
            block_frames: 64,
            ..Options::default()
        };
        std::fs::write(
            &path,
            audio::encode(&audio, options, audio::Limits::default()).unwrap(),
        )
        .unwrap();
        (path, audio)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn strict_proportional_scenes_and_every_control_are_admitted() {
    let scenes = Scenes::load(None).unwrap();
    scenes.check().unwrap();
    for (w, h) in [(280., 180.), (230., 150.), (480., 270.)] {
        let frame = goya_lang::layout(&scenes.main.parsed().scene, w, h);
        for name in [
            "play",
            "stop",
            "previous",
            "next",
            "timeline",
            "volume",
            "path_input",
            "row_9",
            "close",
        ] {
            let n = frame.find(name).unwrap();
            assert!(n.rect.width > 0 && n.rect.height > 0);
            assert!(n.rect.x >= 0 && n.rect.y >= 0);
            assert!(
                n.rect.x + n.rect.width <= w as i64 * 1000
                    && n.rect.y + n.rect.height <= h as i64 * 1000
            );
            if n.text.as_ref().is_some_and(|s| !s.is_empty()) {
                assert!(n.text_size_mp.unwrap_or(0) > 1500);
            }
        }
    }
}
#[test]
fn explorer_uses_real_folders_filters_and_paginates() {
    let t = Temp::new();
    std::fs::create_dir(t.0.join("Albums")).unwrap();
    std::fs::write(t.0.join("ignore.txt"), b"x").unwrap();
    for i in 0..14 {
        std::fs::write(t.0.join(format!("song{i:02}.VVFA")), b"fixture").unwrap();
    }
    let mut b = Browser::new(t.0.clone()).unwrap();
    assert_eq!(b.entries.len(), 15);
    assert!(b.entries[0].directory);
    b.turn(1);
    assert_eq!(b.page, 1);
    assert!(b.row(0).is_some());
    b.turn(100);
    assert_eq!(b.page, 1);
    b.filter = "SONG01".into();
    b.page = 0;
    assert_eq!(b.filtered().len(), 1);
    assert!(b.row_label(0).contains("song01"));
    assert!(b.row(ROWS).is_none());
    let old = b.directory.clone();
    assert!(b.enter(t.0.join("missing")).is_err());
    assert_eq!(b.directory, old);
}
#[test]
fn block_cache_and_seeking_reconstruct_exact_samples() {
    let t = Temp::new();
    let (path, audio) = t.audio();
    let mut track = Track::open(&path).unwrap();
    for (first, count) in [(0, 20), (12, 60), (63, 128), (1000, 500), (2048, 0)] {
        assert_eq!(
            track.frames(first, count).unwrap(),
            audio.samples[first as usize * 2..(first + u64::from(count)) as usize * 2]
        );
    }
    assert!(track.frames(2048, 1).is_err());
    assert_eq!(track.detected, 32768.);
}
#[test]
fn auto_scale_uses_whole_track_peak() {
    // 24-bit stereo: one second at -54 dBFS, then a loud passage. A prefix
    // guess would pick the 16-bit divisor and play the opening 256x too loud.
    let t = Temp::new();
    let path = t.0.join("quiet-intro.vvfa");
    let mut samples: Vec<i32> = (0..48000 * 2).map(|i| (i % 32) * 512 - 8192).collect();
    samples.extend((0..4096 * 2).map(|i| (i % 64) * 200_000 - 6_400_000));
    let audio = Audio {
        rate: 48000,
        channels: 2,
        format: Format::I32,
        samples,
    };
    std::fs::write(
        &path,
        audio::encode(&audio, Options::default(), audio::Limits::default()).unwrap(),
    )
    .unwrap();
    let track = Track::open(&path).unwrap();
    assert_eq!(track.detected, 8_388_608.);
    let (bytes, altered) = engine::stereo(
        &audio.samples[..64],
        track.header,
        Scale::Auto.effective_divisor(track.detected, track.peak),
        1.,
    );
    assert!(!altered);
    // f32 output is exact for 24-bit integers.
    for (i, chunk) in bytes.chunks_exact(4).enumerate() {
        let v = f32::from_le_bytes(chunk.try_into().unwrap());
        assert_eq!(v * 8_388_608., audio.samples[i] as f32);
    }
}
#[test]
fn corrupt_payload_and_malformed_files_are_rejected() {
    let t = Temp::new();
    let (path, _) = t.audio();
    let mut bytes = std::fs::read(&path).unwrap();
    let end = bytes.len() - 1;
    bytes[end] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    assert!(Track::open(&path).is_err());
    std::fs::write(&path, b"VVFA").unwrap();
    assert!(Track::open(&path).is_err());
}
#[test]
fn integer_pcm_scale_and_stereo_output_are_correct() {
    let h = audio::stream::Header {
        rate: 48000,
        channels: 1,
        format: Format::I32,
        frames: 2,
    };
    let (bytes, changed) = engine::stereo(&[16384, -16384], h, 32768., 1.);
    assert!(!changed);
    let floats: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    assert_eq!(floats, vec![0.5, 0.5, -0.5, -0.5]);
    assert_eq!(Scale::Auto.next(), Scale::Bits16);
    assert_eq!(Scale::Bits32.next(), Scale::Auto);
}
#[test]
fn float_special_values_are_silenced_and_output_is_limited() {
    let h = audio::stream::Header {
        rate: 48000,
        channels: 2,
        format: Format::F32Bits,
        frames: 1,
    };
    let (bytes, changed) = engine::stereo(
        &[f32::NAN.to_bits() as i32, 2f32.to_bits() as i32],
        h,
        1.,
        1.,
    );
    assert!(changed);
    assert_eq!(f32::from_le_bytes(bytes[0..4].try_into().unwrap()), 0.);
    assert_eq!(f32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1.);
}
#[test]
fn notification_cards_are_bounded_dismissible_and_expire() {
    let t = Temp::new();
    let mut app = App::new(t.0.clone()).unwrap();
    for i in 0..8 {
        app.notify("Card", format!("message {i}"), false);
    }
    assert_eq!(app.cards.len(), 3);
    assert!(app.cards[0].message.ends_with('7'));
    app.activate("notice_dismiss_1");
    assert_eq!(app.cards.len(), 2);
    for card in &mut app.cards {
        card.until = Instant::now() - Duration::from_secs(1);
    }
    app.tick();
    assert!(app.cards.is_empty());
}
#[test]
fn background_open_seek_stop_and_failure_leave_ui_operational() {
    let t = Temp::new();
    let (path, _) = t.audio();
    let engine = engine::Engine::new();
    engine.send(Command::Open(path, false)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while engine.snapshot().header.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(engine.snapshot().header.is_some());
    assert!(!engine.snapshot().playing);
    engine.send(Command::Seek(120)).unwrap();
    while engine.snapshot().position != 120 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(engine.snapshot().position, 120);
    engine.send(Command::Stop).unwrap();
    while engine.snapshot().position != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(engine.snapshot().position, 0);
    engine
        .send(Command::Open(t.0.join("missing.vvfa"), false))
        .unwrap();
    while !engine.snapshot().notice.is_some_and(|n| n.error) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(engine.snapshot().notice.unwrap().error);
    assert!(engine.snapshot().header.is_some());
}
#[test]
fn scale_above_track_range_warns_with_concrete_numbers() {
    let t = Temp::new();
    let (path, _) = t.audio(); // samples peak at 2047: 16-bit range
    let engine = engine::Engine::new();
    engine.send(Command::Open(path, false)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while engine.snapshot().header.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(engine.snapshot().header.is_some());
    engine.send(Command::Scale(Scale::Bits24)).unwrap();
    while !engine
        .snapshot()
        .notice
        .as_ref()
        .is_some_and(|n| n.title == "Playback scale")
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let notice = engine.snapshot().notice.expect("advisory card");
    assert!(!notice.error);
    assert!(notice.message.contains("clamped"), "{}", notice.message);
    assert!(
        notice.message.contains("16-bit range"),
        "{}",
        notice.message
    );
    assert!(
        notice.message.contains("matches Auto"),
        "{}",
        notice.message
    );
}
#[test]
fn explicit_scale_never_quieter_than_track_range() {
    let h = audio::stream::Header {
        rate: 48000,
        channels: 1,
        format: Format::I32,
        frames: 2,
    };
    let samples = [16384, -8192]; // 16-bit-range data
    let (auto, _) = engine::stereo(
        &samples,
        h,
        Scale::Auto.effective_divisor(32768., 16384),
        1.,
    );
    let (wide, _) = engine::stereo(
        &samples,
        h,
        Scale::Bits24.effective_divisor(32768., 16384),
        1.,
    );
    assert_eq!(auto, wide);
    // A genuine 24-bit track still gets the wider divisor the user asked for.
    assert_eq!(
        Scale::Bits24.effective_divisor(32768., 8_388_608),
        8_388_608.
    );
    assert_eq!(
        Scale::Bits32.effective_divisor(32768., 8_388_608),
        8_388_608.
    );
    assert_eq!(Scale::Bits16.effective_divisor(32768., 8_388_608), 32768.);
    // Auto never clamps: it already uses the whole-track peak.
    assert_eq!(Scale::Auto.effective_divisor(32768., 8_388_608), 32768.);
}
#[test]
fn motion_geometry_is_bounded_and_track_relative() {
    // The BPM sweep and timeline knob stay inside their parent button.
    for phase in [0., 0.25, 0.5, 0.75, 1., -0.5, 1.5] {
        let x = ui::sweep_x(100, 200, 20, phase);
        // Child right edge never leaves the parent: x <= parent_w - child_w.
        assert!((100..=280).contains(&x), "phase {phase} gave x={x}");
    }
    let full = ui::sweep_x(0, 0, 0, 0.5);
    assert_eq!(full, 0);
    // Beat phase wraps on the fixed default BPM (120 until metadata exists).
    assert_eq!(ui::beat_phase(0), 0.);
    assert_eq!(ui::beat_phase(model::BEAT_MS), 0.);
    assert_eq!(ui::beat_phase(1250), 0.5);
    assert!((0. ..1.).contains(&ui::beat_phase(499)));
}
#[test]
fn spectrum_bands_peak_at_a_sine_and_decay() {
    let rate = 48000u32;
    let samples: Vec<i32> = (0..4096)
        .map(|i| {
            let t = std::f64::consts::TAU * 1000. * f64::from(i as u32) / f64::from(rate);
            (t.sin() * 20_000.).round() as i32
        })
        .collect();
    let mut vis = [0f32; engine::VIS_BANDS];
    engine::vis_levels(&samples, 1, rate, Format::I32, &mut vis);
    let peak = vis
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i)
        .expect("bands");
    // 1 kHz falls in the log-spaced band covering 958..1230 Hz (index 12).
    assert_eq!(peak, 12, "bands: {vis:?}");
    assert!(vis[peak] > 0.3, "peak level {}", vis[peak]);
    assert!(vis[0] < vis[peak], "bass band must stay below the sine");
    // Silence decays the previous levels instead of snapping to zero.
    let before = vis[peak];
    engine::vis_levels(&[0; 4096], 1, rate, Format::I32, &mut vis);
    assert!(vis[peak] < before && vis[peak] > 0.5 * before);
}
#[test]
fn scale_matching_track_range_stays_silent() {
    let t = Temp::new();
    let (path, _) = t.audio();
    let engine = engine::Engine::new();
    engine.send(Command::Open(path, false)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while engine.snapshot().header.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let baseline = engine.snapshot().notice.as_ref().map(|n| n.serial);
    engine.send(Command::Scale(Scale::Bits16)).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        engine.snapshot().notice.as_ref().map(|n| n.serial),
        baseline
    );
}
#[test]
fn transport_flags_volume_filter_and_queue_end_are_predictable() {
    let t = Temp::new();
    let mut app = App::new(t.0.clone()).unwrap();
    app.activate("repeat");
    assert!(app.repeat == Repeat::One);
    app.activate("repeat");
    assert!(app.repeat == Repeat::All);
    app.activate("shuffle");
    assert!(app.shuffle);
    app.volume_fraction(2.);
    assert_eq!(app.volume, 100);
    app.activate("mute");
    assert!(app.muted);
    app.volume_fraction(-1.);
    assert_eq!(app.volume, 0);
    assert!(!app.muted);
    app.activate("filter_input");
    app.type_char('P');
    app.type_char('i');
    assert_eq!(app.browser.filter, "Pi");
    app.type_char('\u{8}');
    assert_eq!(app.browser.filter, "P");
    app.repeat = Repeat::Off;
    app.shuffle = false;
    app.current = Some(0);
    app.queue = vec![t.0.join("none.vvfa")];
    app.next(1, true);
    assert_eq!(app.current, Some(0));
    assert_eq!(app.cards[0].title, "Queue finished");
}

fn assert_refused(source: &str, code: &str) -> crate::admission::Refusal {
    let error = crate::admission::admit(source, false).unwrap_err();
    assert_eq!(error.code, code);
    assert!(error.range.start < error.range.end && error.range.end <= source.len());
    assert!(source.is_char_boundary(error.range.start) && source.is_char_boundary(error.range.end));
    error
}
#[test]
fn gssh6_retains_shared_handoff_digest_and_stable_origins() {
    let source = include_str!("../scenes/player.gscene");
    let h = crate::admission::admit(source, false).unwrap();
    assert_eq!(h.contract(), "GSSH/4-live");
    assert!(h.origins().count() > 100);
    let reference = goya_lang::handoff::admit_v4_live(source).unwrap();
    assert_eq!(h.parsed().source_digest, reference.parsed().source_digest);
    let origin = goya_lang::handoff::Origin::Property {
        element: "player.play".into(),
        property: "fill".into(),
    };
    let range = h.origin(&origin).unwrap();
    assert!(source[range.start..range.end].contains("fill:"));
}
#[test]
fn gssh6_refuses_unimplemented_properties_at_exact_utf8_ranges() {
    let source = include_str!("../scenes/player.gscene");
    for property in [
        "stroke: #fff;",
        "scroll: true;",
        "text-anchor: end;",
        "wrap: 40;",
    ] {
        let changed = format!(
            "// 🟢 UTF-8\n{}",
            source.replacen("fill: #0b111b;", &format!("fill: #0b111b; {property}"), 1)
        );
        let error = assert_refused(&changed, "VVFA-GSSH6-E002");
        assert_eq!(&changed[error.range.start..error.range.end], property);
    }
}
#[test]
fn gssh6_refuses_valid_shared_state_instead_of_dropping_it() {
    let source = include_str!(
        "/home/sal/goya/crates/goya-lang/tests/corpus/accept/gssh4-live-text-from.gscene"
    );
    assert!(goya_lang::handoff::admit_v4_live(source).is_ok());
    assert_refused(source, "VVFA-GSSH6-E001");
}
#[test]
fn gssh6_refuses_platform_and_persistence_declarations() {
    let source = include_str!("../scenes/player.gscene");
    for declaration in [
        "@platform linux { \"media.playback\": cede; }",
        "@persistence { cache_targets: null; }",
    ] {
        let changed = source.replacen(
            "@ontology vvfa_player {",
            &format!("@ontology vvfa_player {{ {declaration}"),
            1,
        );
        let error = assert_refused(&changed, "VVFA-GSSH6-E001");
        let expected = if declaration.starts_with("@platform") {
            "\"media.playback\": cede;"
        } else {
            declaration
        };
        assert_eq!(&changed[error.range.start..error.range.end], expected);
    }
}
#[test]
fn gssh6_refuses_binding_identity_and_element_kind_drift() {
    let source = include_str!("../scenes/player.gscene");
    assert_refused(
        &source.replace("player.play\"", "player.renamed_play\""),
        "VVFA-GSSH6-E003",
    );
    assert_refused(
        &source.replace("@button play {", "@cell play {"),
        "VVFA-GSSH6-E004",
    );
    assert_refused(
        &source.replace(
            "@button play { id: \"player.play\";",
            "@button unknown { id: \"player.unknown\";",
        ),
        "VVFA-GSSH6-E004",
    );
}
#[test]
fn gssh6_refuses_3d_geometry_and_missing_controls() {
    let source = include_str!("../scenes/player.gscene");
    let changed = source.replacen("position_p: (0,0,0)", "position_p: (0,0,1)", 1);
    assert_refused(&changed, "VVFA-GSSH6-E005");
    let changed = source
        .lines()
        .filter(|line| !line.contains("@button play {"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_refused(&changed, "VVFA-GSSH6-E006");
}
#[test]
fn gssh6_preserves_shared_strict_refusals() {
    let source = include_str!("../scenes/player.gscene")
        .replace("fill: #0b111b;", "fill: #0b111b; frobnicate: 1;");
    assert_refused(&source, "GY-E1001");
}

#[test]
fn gssh6_refuses_notification_root_paint_and_oversize_sources() {
    let source = include_str!("../scenes/notifications.gscene")
        .replace("id: \"notices.root\";", "id: \"notices.root\"; fill: #f00;");
    let error = crate::admission::admit(&source, true).unwrap_err();
    assert_eq!(error.code, "VVFA-GSSH6-E002");
    assert_eq!(&source[error.range.start..error.range.end], "fill: #f00;");
    let large = " ".repeat(1024 * 1024 + 1);
    let error = crate::admission::admit(&large, false).unwrap_err();
    assert_eq!(error.code, "VVFA-GSSH6-E007");
}
