use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        loop {
            let dir = std::env::temp_dir().join(format!(
                "vvfs-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("fixture: {e}"),
            }
        }
    }
    fn put(&self, name: &str, data: &[u8]) {
        fs::write(self.0.join(name), data).unwrap();
    }
    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }
    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }
    fn invoke(&self, expected: bool, args: &[&str]) {
        let out = Command::new(env!("CARGO_BIN_EXE_vvf"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            expected,
            "{args:?} stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fn encode(&self, output: &str, salt: u8) {
        let mut raw = b"RGBV".to_vec();
        for field in [3_u32, 2, 1, 24, 4] {
            raw.extend(field.to_le_bytes());
        }
        raw.extend((0_u8..72).map(|p| p.wrapping_mul(3).wrapping_add(salt)));
        self.put("samples.rgbv", &raw);
        self.invoke(
            true,
            &[
                "encode",
                "samples.rgbv",
                "-o",
                output,
                "--max-error",
                "0",
                "--tiled",
                "--memory-profile",
                "consumer",
            ],
        );
        self.invoke(true, &["verify", output, "--source", "samples.rgbv"]);
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn exact_roundtrip_binds_colour_and_rejects_malformed_without_overwrite() {
    let f = Fixture::new();
    f.encode("colour.vvf", 7);
    f.encode("other.vvf", 9);
    let colour = f.read("colour.vvf");
    assert_ne!(colour, f.read("other.vvf"));
    let depth: Vec<u8> = (0_u16..24)
        .flat_map(|i| (500 + i * 1201).to_le_bytes())
        .collect();
    for n in [47, 49] {
        let mut bad = depth.clone();
        bad.resize(n, 1);
        f.put("bad.u16", &bad);
        f.invoke(
            false,
            &["spatial-pack", "colour.vvf", "bad.u16", "bound.vvfs"],
        );
        assert!(!f.exists("bound.vvfs"));
    }
    f.put("depth.u16", &depth);
    f.invoke(
        true,
        &["spatial-pack", "colour.vvf", "depth.u16", "bound.vvfs"],
    );
    let bound = f.read("bound.vvfs");
    assert!(!bound.is_empty());
    f.invoke(true, &["spatial-info", "colour.vvf", "bound.vvfs"]);
    f.invoke(
        true,
        &["spatial-extract", "colour.vvf", "bound.vvfs", "out.u16"],
    );
    f.invoke(
        false,
        &["spatial-pack", "colour.vvf", "depth.u16", "bound.vvfs"],
    );
    f.invoke(
        false,
        &["spatial-extract", "colour.vvf", "bound.vvfs", "out.u16"],
    );
    assert_eq!(f.read("out.u16"), depth);
    assert_eq!(f.read("bound.vvfs"), bound);
    assert_eq!(f.read("colour.vvf"), colour);
    f.invoke(false, &["spatial-info", "other.vvf", "bound.vvfs"]);
    f.invoke(
        false,
        &["spatial-extract", "other.vvf", "bound.vvfs", "rejected.u16"],
    );
    assert!(!f.exists("rejected.u16"));
    let mut head_flip = bound.clone();
    head_flip[0] ^= 0x80;
    let mut tail_flip = bound.clone();
    *tail_flip.last_mut().unwrap() ^= 0x01;
    let mut extra = bound.clone();
    extra.push(0);
    for malformed in [
        head_flip,
        tail_flip,
        bound[..bound.len() - 1].to_vec(),
        extra,
    ] {
        f.put("bad.vvfs", &malformed);
        f.invoke(false, &["spatial-info", "colour.vvf", "bad.vvfs"]);
        f.invoke(
            false,
            &["spatial-extract", "colour.vvf", "bad.vvfs", "rejected.u16"],
        );
        assert!(!f.exists("rejected.u16"));
    }
}
