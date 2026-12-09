use std::{fs, io::Write};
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
    if data.len() % 2 != 0 {
        body.push(0);
    }
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

fn wav_extensible(subtype: u32, channels: u16, bits: u16, valid_bits: u16, data: &[u8]) -> Vec<u8> {
    let align = channels * bits / 8;
    let mut fmt = Vec::new();
    fmt.extend(0xfffeu16.to_le_bytes());
    fmt.extend(channels.to_le_bytes());
    fmt.extend(48000u32.to_le_bytes());
    fmt.extend((48000 * u32::from(align)).to_le_bytes());
    fmt.extend(align.to_le_bytes());
    fmt.extend(bits.to_le_bytes());
    fmt.extend(22u16.to_le_bytes());
    fmt.extend(valid_bits.to_le_bytes());
    fmt.extend(3u32.to_le_bytes());
    fmt.extend(subtype.to_le_bytes());
    fmt.extend([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    let mut body = b"WAVEfmt ".to_vec();
    body.extend((fmt.len() as u32).to_le_bytes());
    body.extend(fmt);
    body.extend(b"data");
    body.extend((data.len() as u32).to_le_bytes());
    body.extend(data);
    if data.len() % 2 != 0 {
        body.push(0);
    }
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

fn append_wav_chunk(file: &mut Vec<u8>, id: &[u8; 4], data: &[u8]) {
    file.extend(id);
    file.extend((data.len() as u32).to_le_bytes());
    file.extend(data);
    if data.len() % 2 != 0 {
        file.push(0);
    }
    let riff_size = (file.len() - 8) as u32;
    file[4..8].copy_from_slice(&riff_size.to_le_bytes());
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
            wav(
                1,
                2,
                16,
                &s16.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
                true,
            ),
            s16.iter().map(|&v| i32::from(v)).collect(),
        ),
        (
            "u8",
            wav(1, 1, 8, &[0, 128, 255, 1], false),
            vec![-128, 0, 127, -127],
        ),
        (
            "s24",
            wav(
                1,
                1,
                24,
                &[0xff, 0xff, 0x7f, 0x00, 0x00, 0x80, 0x01, 0x00, 0x00],
                false,
            ),
            vec![8_388_607, -8_388_608, 1],
        ),
        (
            "s32",
            wav(
                1,
                1,
                32,
                &i32::MIN
                    .to_le_bytes()
                    .into_iter()
                    .chain(0i32.to_le_bytes())
                    .chain(i32::MAX.to_le_bytes())
                    .collect::<Vec<_>>(),
                false,
            ),
            vec![i32::MIN, 0, i32::MAX],
        ),
    ];
    for (name, file, expected) in cases {
        let source = root.join(format!("{name}.wav"));
        fs::write(&source, file).unwrap();
        for (tag, opts) in [
            ("lpc", vec!["--lpc", "--rice", "--rice-partitions"]),
            ("arch", vec!["--profile", "archival"]),
        ] {
            let e = root.join(format!("{name}-{tag}.vvfa"));
            let d = root.join(format!("{name}-{tag}.pcm"));
            let mut args = vec![
                "audio-encode",
                source.to_str().unwrap(),
                "-o",
                e.to_str().unwrap(),
            ];
            args.extend(opts.iter().copied());
            run(&args).unwrap();
            run(&[
                "audio-decode",
                e.to_str().unwrap(),
                "-o",
                d.to_str().unwrap(),
            ])
            .unwrap();
            let want: Vec<u8> = expected.iter().flat_map(|v| v.to_le_bytes()).collect();
            assert_eq!(fs::read(&d).unwrap(), want, "{name} {tag}");

            let parallel = root.join(format!("{name}-{tag}-parallel.vvfa"));
            let mut parallel_args = vec![
                "audio-encode",
                source.to_str().unwrap(),
                "-o",
                parallel.to_str().unwrap(),
            ];
            parallel_args.extend(opts.iter().copied());
            parallel_args.extend(["--workers", "2"]);
            run(&parallel_args).unwrap();
            assert_eq!(fs::read(&parallel).unwrap(), fs::read(&e).unwrap());
        }
    }
    let f32_samples = [
        f32::NAN.to_bits(),
        (-0.0f32).to_bits(),
        0x0000_0001,
        0x7f80_0000,
    ];
    let source = root.join("float.wav");
    fs::write(
        &source,
        wav(
            3,
            2,
            32,
            &f32_samples
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
            false,
        ),
    )
    .unwrap();
    let e = root.join("float.vvfa");
    let d = root.join("float.pcm");
    run(&[
        "audio-encode",
        source.to_str().unwrap(),
        "-o",
        e.to_str().unwrap(),
        "--profile",
        "archival",
    ])
    .unwrap();
    run(&[
        "audio-decode",
        e.to_str().unwrap(),
        "-o",
        d.to_str().unwrap(),
    ])
    .unwrap();
    assert_eq!(
        fs::read(&d).unwrap(),
        f32_samples
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>()
    );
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
        let mut all = vec![
            "audio-encode",
            s.to_str().unwrap(),
            "-o",
            bad.to_str().unwrap(),
        ];
        all.extend(args);
        assert!(run(&all).is_err());
        assert!(!bad.exists());
    }
    let mut truncated = fs::read(&s).unwrap();
    truncated.truncate(truncated.len() - 3);
    let t = root.join("truncated.wav");
    fs::write(&t, truncated).unwrap();
    assert!(run(&[
        "audio-encode",
        t.to_str().unwrap(),
        "-o",
        bad.to_str().unwrap()
    ])
    .is_err());
    assert!(!bad.exists());
    let odd = root.join("odd.wav");
    fs::write(&odd, wav(1, 2, 12, &[0; 6], false)).unwrap();
    assert!(run(&[
        "audio-encode",
        odd.to_str().unwrap(),
        "-o",
        bad.to_str().unwrap()
    ])
    .is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn wav_extensible_exactness_strict_geometry_and_staging_publication() {
    let root = std::env::temp_dir().join(format!("vvf-audio-strict-wav-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let run =
        |args: &[&str]| super::audio::run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let pcm = [i16::MIN, -1, 0, i16::MAX];
    let pcm_bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
    let source = root.join("extensible.wav");
    let encoded = root.join("extensible.vvfa");
    let decoded = root.join("extensible.pcm");
    fs::write(&source, wav_extensible(1, 2, 16, 16, &pcm_bytes)).unwrap();
    run(&[
        "audio-encode",
        source.to_str().unwrap(),
        "-o",
        encoded.to_str().unwrap(),
    ])
    .unwrap();
    run(&[
        "audio-decode",
        encoded.to_str().unwrap(),
        "-o",
        decoded.to_str().unwrap(),
    ])
    .unwrap();
    let expected: Vec<u8> = pcm
        .iter()
        .map(|v| i32::from(*v))
        .flat_map(i32::to_le_bytes)
        .collect();
    assert_eq!(fs::read(&decoded).unwrap(), expected);

    let float_bits = [0x7fc0_1234u32, 0x8000_0000, 0x0000_0001, 0xff80_0000];
    let float_bytes: Vec<u8> = float_bits.iter().flat_map(|v| v.to_le_bytes()).collect();
    let float_wav = root.join("extensible-float.wav");
    let float_vvfa = root.join("extensible-float.vvfa");
    let float_pcm = root.join("extensible-float.pcm");
    fs::write(&float_wav, wav_extensible(3, 2, 32, 32, &float_bytes)).unwrap();
    run(&[
        "audio-encode",
        float_wav.to_str().unwrap(),
        "-o",
        float_vvfa.to_str().unwrap(),
    ])
    .unwrap();
    run(&[
        "audio-decode",
        float_vvfa.to_str().unwrap(),
        "-o",
        float_pcm.to_str().unwrap(),
    ])
    .unwrap();
    assert_eq!(fs::read(&float_pcm).unwrap(), float_bytes);

    let mut malformed = vec![
        wav(1, 1, 16, &[0, 0], false),
        wav(1, 1, 16, &[0, 0], false),
        wav(1, 1, 16, &[0, 0], false),
        wav(1, 1, 16, &[0, 0], false),
        wav(1, 1, 16, &[0, 0], false),
        wav(1, 1, 16, &[0, 0], false),
        wav(1, 1, 16, &[0, 0], false),
        wav_extensible(1, 2, 16, 12, &pcm_bytes),
        wav_extensible(1, 2, 16, 16, &pcm_bytes),
        wav_extensible(1, 2, 16, 16, &pcm_bytes),
    ];
    // RIFF extent must equal the physical envelope, including the odd pad byte.
    let short_extent = ((malformed[0].len() - 8) as u32) - 1;
    malformed[0][4..8].copy_from_slice(&short_extent.to_le_bytes());
    let long_extent = ((malformed[1].len() - 8) as u32) + 1;
    malformed[1][4..8].copy_from_slice(&long_extent.to_le_bytes());
    // Corrupt byteRate, blockAlign, duplicate fmt, duplicate data, and an oversized data chunk.
    malformed[2][28..32].copy_from_slice(&1u32.to_le_bytes());
    malformed[3][32..34].copy_from_slice(&3u16.to_le_bytes());
    let original_fmt = malformed[4][20..36].to_vec();
    append_wav_chunk(&mut malformed[4], b"fmt ", &original_fmt);
    append_wav_chunk(&mut malformed[5], b"data", &[0, 0]);
    malformed[6][40..44].copy_from_slice(&6u32.to_le_bytes());
    // Reduced valid precision and a noncanonical full subtype GUID are refused.
    malformed[8][47] ^= 0x40;
    malformed[9][36..38].copy_from_slice(&21u16.to_le_bytes());
    malformed.extend([
        b"RIFF".to_vec(),
        b"RIFF\x04\x00\x00\x00WAVE".to_vec(),
        b"RIFF\x05\x00\x00\x00WAVEx".to_vec(),
        b"RF64".to_vec(),
        b"BW64".to_vec(),
        b"RIFX".to_vec(),
    ]);
    for (index, bytes) in malformed.into_iter().enumerate() {
        let raw_settings = bytes.len() == 4;
        let bad_source = root.join(format!("bad-{index}.wav"));
        let bad_output = root.join(format!("bad-{index}.vvfa"));
        fs::write(&bad_source, bytes).unwrap();
        let mut args = vec![
            "audio-encode",
            bad_source.to_str().unwrap(),
            "-o",
            bad_output.to_str().unwrap(),
        ];
        if raw_settings {
            args.extend(["--rate", "48000", "--channels", "1"]);
        }
        assert!(run(&args).is_err(), "case {index}");
        assert!(!bad_output.exists(), "case {index} published output");
    }

    // The final path stays absent until commit; a racing creator wins atomically.
    let (mut stage, mut file) =
        super::audio::Output::create(root.join("staged.pcm").to_str().unwrap()).unwrap();
    file.write_all(b"complete staged bytes").unwrap();
    file.flush().unwrap();
    drop(file);
    assert!(!root.join("staged.pcm").exists());
    stage.commit().unwrap();
    assert_eq!(
        fs::read(root.join("staged.pcm")).unwrap(),
        b"complete staged bytes"
    );
    drop(stage);

    let (mut stage, mut file) =
        super::audio::Output::create(root.join("raced.pcm").to_str().unwrap()).unwrap();
    file.write_all(b"staged").unwrap();
    file.flush().unwrap();
    drop(file);
    fs::write(root.join("raced.pcm"), b"winner").unwrap();
    assert!(stage.commit().is_err());
    drop(stage);
    assert_eq!(fs::read(root.join("raced.pcm")).unwrap(), b"winner");
    assert!(run(&[]).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn balanced_profile_matches_explicit_settings_and_respects_option_order() {
    let root = std::env::temp_dir().join(format!("vvf-audio-balanced-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let source = root.join("source.pcm");
    let decoded = root.join("decoded.pcm");
    let samples: Vec<i32> = (0..5000).map(|n| (n * 29) % 65_521 - 32_760).collect();
    let raw: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    fs::write(&source, &raw).unwrap();
    let run = |args: &[String]| super::audio::run(args);
    let encode = |name: &str, extra: &[&str]| {
        let output = root.join(name);
        let mut args = vec![
            "audio-encode".to_string(),
            source.display().to_string(),
            "-o".to_string(),
            output.display().to_string(),
            "--rate".to_string(),
            "48000".to_string(),
            "--channels".to_string(),
            "1".to_string(),
        ];
        args.extend(extra.iter().map(|value| value.to_string()));
        run(&args).unwrap();
        output
    };
    let default = encode("default.vvfa", &["--profile", "default"]);
    let balanced = encode("balanced.vvfa", &["--profile", "balanced"]);
    let explicit = encode(
        "explicit.vvfa",
        &[
            "--profile",
            "default",
            "--rice",
            "--lpc",
            "--rice-partitions",
            "--block-frames",
            "4096",
            "--no-psdr",
        ],
    );
    let profile_reset = encode(
        "profile-reset.vvfa",
        &["--rice", "--lpc", "--profile", "default"],
    );
    let profile_override = encode(
        "profile-override.vvfa",
        &["--profile", "default", "--profile", "balanced"],
    );
    assert_eq!(fs::read(&balanced).unwrap(), fs::read(&explicit).unwrap());
    assert_eq!(
        fs::read(&balanced).unwrap(),
        fs::read(&profile_override).unwrap()
    );
    assert_eq!(
        fs::read(&default).unwrap(),
        fs::read(&profile_reset).unwrap()
    );
    assert_ne!(
        fs::read(&balanced).unwrap()[7],
        fs::read(&default).unwrap()[7]
    );
    let decode_args = vec![
        "audio-decode".to_string(),
        balanced.display().to_string(),
        "-o".to_string(),
        decoded.display().to_string(),
    ];
    run(&decode_args).unwrap();
    assert_eq!(fs::read(&decoded).unwrap(), raw);
    fs::remove_dir_all(root).unwrap();
}
