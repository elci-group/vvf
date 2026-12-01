use std::{fs, process::Command};
#[test]
fn streaming_cli_roundtrip_refusal_and_cleanup() {
    let root = std::env::temp_dir().join(format!("vvf-audio-cli-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let source = root.join("in.pcm");
    let encoded = root.join("out.vvfa");
    let decoded = root.join("out.pcm");
    let samples: Vec<u8> = (0..4100i32).flat_map(i32::to_le_bytes).collect();
    fs::write(&source, &samples).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vvf"))
            .args(args)
            .output()
            .unwrap()
    };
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
    .status
    .success());
    assert!(run(&["audio-decode", e, "-o", d]).status.success());
    assert_eq!(fs::read(&decoded).unwrap(), samples);
    assert!(!run(&["audio-decode", e, "-o", d]).status.success());
    assert_eq!(fs::read(&decoded).unwrap(), samples);
    fs::remove_file(&decoded).unwrap();
    assert!(!run(&["audio-decode", e, "-o", d, "--max-samples", "1"])
        .status
        .success());
    assert!(!decoded.exists());
    let mut corrupt = fs::read(&encoded).unwrap();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&encoded, corrupt).unwrap();
    assert!(!run(&["audio-decode", e, "-o", d]).status.success());
    assert!(!decoded.exists());
    fs::remove_dir_all(root).unwrap();
}
