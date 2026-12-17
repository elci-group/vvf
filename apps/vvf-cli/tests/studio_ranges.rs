use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn studio_tiled_range_stdout_matches_original_across_windows() {
    let path = std::env::temp_dir().join(format!(
        "vvf-studio-range-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    let temp = Temp(path);
    let source = temp.0.join("source.rgbv");
    let native = temp.0.join("encoded.vvf");
    let width = 24u32;
    let height = 17u32;
    let frame_bytes = (width * height * 3) as usize;
    let mut original = b"RGBV".to_vec();
    for x in [width, height, 1001, 24000, 10] {
        original.extend(x.to_le_bytes());
    }
    original
        .extend((0..(10 * frame_bytes)).map(|n| (n.wrapping_mul(73).wrapping_add(n / 23)) as u8));
    fs::write(&source, &original).unwrap();
    let vvf = env!("CARGO_BIN_EXE_vvf");
    let encoded = Command::new(vvf)
        .args([
            "encode",
            source.to_str().unwrap(),
            "-o",
            native.to_str().unwrap(),
            "--tiled",
            "--tile-edge",
            "16",
            "--window-frames",
            "3",
            "--no-spill",
            "--max-error",
            "0",
            "--workers",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        encoded.status.success(),
        "{}",
        String::from_utf8_lossy(&encoded.stderr)
    );
    let metadata = Command::new(vvf)
        .args(["metadata", native.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(metadata.status.success());
    assert_eq!(
        String::from_utf8(metadata.stdout).unwrap(),
        "width=24 height=17 frames=10 timebase=1001/24000\n"
    );
    for &(start, end) in &[(0usize, 1usize), (2, 7), (9, 10)] {
        let ranged = Command::new(vvf)
            .args([
                "decode",
                native.to_str().unwrap(),
                "-o",
                "-",
                "--no-afro",
                "--decode-n",
                "0",
                "--workers",
                "1",
                "--window-frames",
                "2",
                "--start",
                &start.to_string(),
                "--end",
                &end.to_string(),
            ])
            .env("VVF_PROGRESSIVE", "0")
            .output()
            .unwrap();
        assert!(
            ranged.status.success(),
            "{}",
            String::from_utf8_lossy(&ranged.stderr)
        );
        let mut expected = original[..20].to_vec();
        expected.extend(((end - start) as u32).to_le_bytes());
        expected.extend(&original[24 + start * frame_bytes..24 + end * frame_bytes]);
        assert_eq!(ranged.stdout, expected, "range {start}..{end}");
    }
    let invalid = temp.0.join("invalid.rgbv");
    let out = Command::new(vvf)
        .args([
            "decode",
            native.to_str().unwrap(),
            "-o",
            invalid.to_str().unwrap(),
            "--no-afro",
            "--start",
            "10",
            "--end",
            "11",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!invalid.exists());
}
