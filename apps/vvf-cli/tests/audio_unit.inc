use std::fs;
#[test]
fn streaming_cli_roundtrip_refusal_and_cleanup() {
    let root = std::env::temp_dir().join(format!("vvf-audio-cli-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let source = root.join("in.pcm");
    let encoded = root.join("out.vvfa");
    let decoded = root.join("out.pcm");
    let samples: Vec<u8> = (0..4100i32).flat_map(i32::to_le_bytes).collect();
    fs::write(&source, &samples).unwrap();
    let run =
        |args: &[&str]| super::audio::run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let s = source.to_str().unwrap();
    let e = encoded.to_str().unwrap();
    let d = decoded.to_str().unwrap();
    assert!(run(&[
        "audio-encode",
        s,
        "-o",
        e,
        "--rate",
        "48000",
        "--channels",
        "2"
    ])
    .is_ok());
    assert!(run(&["audio-decode", e, "-o", d]).is_ok());
    assert_eq!(fs::read(&decoded).unwrap(), samples);
    assert!(!run(&["audio-decode", e, "-o", d]).is_ok());
    assert_eq!(fs::read(&decoded).unwrap(), samples);
    fs::remove_file(&decoded).unwrap();
    assert!(!run(&["audio-decode", e, "-o", d, "--max-samples", "1"]).is_ok());
    assert!(!decoded.exists());
    let mut corrupt = fs::read(&encoded).unwrap();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&encoded, corrupt).unwrap();
    assert!(!run(&["audio-decode", e, "-o", d]).is_ok());
    assert!(!decoded.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn parallel_cli_and_sample_seek() {
    let root = std::env::temp_dir().join(format!("vvf-audio-parallel-cli-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let source = root.join("source.pcm");
    let serial = root.join("serial.vvfa");
    let parallel = root.join("parallel.vvfa");
    let selected = root.join("range.pcm");
    let raw: Vec<u8> = (0..8000i32).flat_map(i32::to_le_bytes).collect();
    fs::write(&source, &raw).unwrap();
    let call = |args: Vec<String>| super::audio::run(&args);
    let encode = |output: &std::path::Path, parallel: bool| {
        let mut args = vec![
            "audio-encode".to_string(),
            source.display().to_string(),
            "-o".into(),
            output.display().to_string(),
            "--rate".into(),
            "48000".into(),
            "--channels".into(),
            "2".into(),
        ];
        if parallel {
            args.extend([
                "--workers".into(),
                "3".into(),
                "--queue-blocks".into(),
                "2".into(),
            ]);
        }
        call(args)
    };
    encode(&serial, false).unwrap();
    encode(&parallel, true).unwrap();
    assert_eq!(fs::read(&serial).unwrap(), fs::read(&parallel).unwrap());
    let args = vec![
        "audio-decode".to_string(),
        parallel.display().to_string(),
        "-o".into(),
        selected.display().to_string(),
        "--start".into(),
        "1023".into(),
        "--frames".into(),
        "7".into(),
    ];
    call(args).unwrap();
    assert_eq!(fs::read(&selected).unwrap(), raw[1023 * 8..1030 * 8]);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn decode_ahead_cli_is_exact_and_removes_failed_outputs() {
    let root = std::env::temp_dir().join(format!("vvf-audio-lane-cli-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let source = root.join("input.vvfa");
    let output = root.join("out.pcm");
    let a = vvf_container::audio::Audio {
        rate: 48000,
        channels: 2,
        format: vvf_container::audio::Format::I32,
        samples: (0..8192).collect(),
    };
    let mut encoded = vvf_container::audio::encode(
        &a,
        vvf_container::audio::Options::default(),
        vvf_container::audio::Limits::default(),
    )
    .unwrap();
    fs::write(&source, &encoded).unwrap();
    let run = |tail: &[&str]| {
        let mut args = vec![
            "audio-decode".to_string(),
            source.display().to_string(),
            "-o".into(),
            output.display().to_string(),
        ];
        args.extend(tail.iter().map(|v| v.to_string()));
        super::audio::run(&args)
    };
    run(&["--decode-ahead-blocks", "1"]).unwrap();
    assert_eq!(
        fs::read(&output).unwrap(),
        a.samples
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect::<Vec<_>>()
    );
    fs::remove_file(&output).unwrap();
    assert!(run(&["--decode-ahead-blocks", "0"]).is_err());
    assert!(!output.exists());
    assert!(run(&["--decode-ahead-blocks", "1", "--start", "0"]).is_err());
    assert!(!output.exists());
    assert!(run(&["--decode-memory-bytes", "1"]).is_err());
    assert!(!output.exists());
    *encoded.last_mut().unwrap() ^= 1;
    fs::write(&source, encoded).unwrap();
    assert!(run(&["--decode-ahead-blocks", "2"]).is_err());
    assert!(!output.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn rice_and_adaptive_cli_roundtrip() {
    let root = std::env::temp_dir().join(format!("vvf-audio-residual-cli-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let source = root.join("source.pcm");
    let encoded = root.join("out.vvfa");
    let decoded = root.join("decoded.pcm");
    let mut seed = 17u32;
    let samples: Vec<i32> = (0..2048)
        .map(|n| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if n % 1024 < 512 {
                0
            } else {
                seed as i32
            }
        })
        .collect();
    let raw: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    fs::write(&source, &raw).unwrap();
    let run = |args: Vec<String>| super::audio::run(&args);
    run(vec![
        "audio-encode".into(),
        source.display().to_string(),
        "-o".into(),
        encoded.display().to_string(),
        "--rate".into(),
        "48000".into(),
        "--channels".into(),
        "1".into(),
        "--rice".into(),
        "--adaptive-blocks".into(),
        "--workers".into(),
        "2".into(),
    ])
    .unwrap();
    run(vec![
        "audio-decode".into(),
        encoded.display().to_string(),
        "-o".into(),
        decoded.display().to_string(),
        "--decode-ahead-blocks".into(),
        "2".into(),
    ])
    .unwrap();
    assert_eq!(fs::read(&decoded).unwrap(), raw);
    assert_eq!(fs::read(&encoded).unwrap()[7], 1);
    fs::remove_dir_all(root).unwrap();
}

fn wav(tag: u16, channels: u16, bits: u16, data: &[u8], extra_chunk: bool) -> Vec<u8> {
    let align = channels * bits / 8;
    let mut fmt = Vec::new();
    fmt.extend(tag.to_le_bytes());
    fmt.extend(channels.to_le_bytes());
    fmt.extend(44100u32.to_le_bytes());
    fmt.extend((44100 * u32::from(align)).to_le_bytes());
    fmt.extend(align.to_le_bytes());
    fmt.extend(bits.to_le_bytes());
    let mut body = b"WAVE".to_vec();
    if extra_chunk {
        // Odd-sized chunk exercises RIFF pad-byte handling.
        body.extend(b"LIST\x03\x00\x00\x00abc\x00");
    }
    body.extend(b"fmt ");
    body.extend((fmt.len() as u32).to_le_bytes());
    body.extend(fmt);
    body.extend(b"data");
    body.extend((data.len() as u32).to_le_bytes());
    body.extend(data);
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

#[test]
fn wav_ingestion_lpc_and_archival_profile() {
    let root = std::env::temp_dir().join(format!("vvf-audio-wav-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let run =
        |args: &[&str]| super::audio::run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let frames = 5000i32;
    let s16: Vec<i16> = (0..frames * 2)
        .map(|n| ((n / 2 * 37) % 2000 - 1000 + (n % 2) * 3) as i16 * 16)
        .collect();
    let cases: Vec<(&str, Vec<u8>, Vec<i32>)> = vec![
        (
            "s16",
            wav(1, 2, 16, &s16.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(), true),
            s16.iter().map(|&v| i32::from(v)).collect(),
        ),
        (
            "u8",
            wav(1, 1, 8, &[0, 128, 255, 1], false),
            vec![-128, 0, 127, -127],
        ),
        (
            "s24",
            wav(1, 1, 24, &[0xff, 0xff, 0x7f, 0x00, 0x00, 0x80, 0x01, 0x00, 0x00], false),
            vec![8_388_607, -8_388_608, 1],
        ),
    ];
    for (name, file, expected) in cases {
        let source = root.join(format!("{name}.wav"));
        fs::write(&source, file).unwrap();
        for (tag, opts) in [("lpc", vec!["--lpc", "--rice", "--rice-partitions"]), ("arch", vec!["--profile", "archival"])] {
            let e = root.join(format!("{name}-{tag}.vvfa"));
            let d = root.join(format!("{name}-{tag}.pcm"));
            let mut args = vec!["audio-encode", source.to_str().unwrap(), "-o", e.to_str().unwrap()];
            args.extend(opts);
            run(&args).unwrap();
            run(&["audio-decode", e.to_str().unwrap(), "-o", d.to_str().unwrap()]).unwrap();
            let want: Vec<u8> = expected.iter().flat_map(|v| v.to_le_bytes()).collect();
            assert_eq!(fs::read(&d).unwrap(), want, "{name} {tag}");
        }
    }
    let f32_samples = [f32::NAN.to_bits(), (-0.0f32).to_bits(), 0x0000_0001, 0x7f80_0000];
    let source = root.join("float.wav");
    fs::write(&source, wav(3, 2, 32, &f32_samples.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(), false)).unwrap();
    let e = root.join("float.vvfa");
    let d = root.join("float.pcm");
    run(&["audio-encode", source.to_str().unwrap(), "-o", e.to_str().unwrap(), "--profile", "archival"]).unwrap();
    run(&["audio-decode", e.to_str().unwrap(), "-o", d.to_str().unwrap()]).unwrap();
    assert_eq!(fs::read(&d).unwrap(), f32_samples.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    // Contradicting options, unknown profiles and malformed WAV are refused
    // without leaving an output behind.
    let s = root.join("s16.wav");
    let bad = root.join("bad.vvfa");
    for args in [
        vec!["--channels", "1"],
        vec!["--rate", "48000"],
        vec!["--format", "f32-bits"],
        vec!["--profile", "fastest"],
    ] {
        let mut all = vec!["audio-encode", s.to_str().unwrap(), "-o", bad.to_str().unwrap()];
        all.extend(args);
        assert!(run(&all).is_err());
        assert!(!bad.exists());
    }
    let mut truncated = fs::read(&s).unwrap();
    truncated.truncate(truncated.len() - 3);
    let t = root.join("truncated.wav");
    fs::write(&t, truncated).unwrap();
    assert!(run(&["audio-encode", t.to_str().unwrap(), "-o", bad.to_str().unwrap()]).is_err());
    assert!(!bad.exists());
    let odd = root.join("odd.wav");
    fs::write(&odd, wav(1, 2, 12, &[0; 6], false)).unwrap();
    assert!(run(&["audio-encode", odd.to_str().unwrap(), "-o", bad.to_str().unwrap()]).is_err());
    fs::remove_dir_all(root).unwrap();
}
