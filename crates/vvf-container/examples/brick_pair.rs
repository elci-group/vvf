//! VVF-FDR-001 §7: per-brick attribution between two tiled encodes of the
//! same source (same plan). `brick_pair A.vvf B.vvf` prints, per pair of
//! brick kinds (programme, or the samples family), the brick count and
//! the bytes in A and in B.
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;
use vvf_container::coded::coded_mode;
use vvf_container::tiled::TiledFile;
use vvf_core::tiled::BrickSource;
use vvf_core::Limits;

fn kind(bytes: &[u8]) -> &'static str {
    match coded_mode(bytes) {
        Some("programme") | None => "programme",
        Some(m) if m.contains("energy") || m.contains("blend") => "refined-samples",
        Some(_) => "samples",
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let limits = Limits {
        max_file_bytes: usize::MAX / 4,
        max_output_bytes: 4 << 30,
        max_work: usize::MAX / 4,
        ..Limits::default()
    };
    let open = |p: &str| {
        TiledFile::open(BufReader::new(File::open(p).expect("open")), &limits).expect("tiled file")
    };
    let (mut a, mut b) = (open(&args[1]), open(&args[2]));
    let count = a.plan().brick_count();
    assert_eq!(count, b.plan().brick_count(), "different plans");
    // `brick_pair A B N...`: also list bricks N (mode and bytes in each).
    for n in args.iter().skip(3) {
        let n: usize = n.parse().expect("brick index");
        let x = a.brick_bytes(n, &limits).expect("brick a");
        let y = b.brick_bytes(n, &limits).expect("brick b");
        eprintln!(
            "brick {n}: {:?} {} / {:?} {}",
            coded_mode(&x),
            x.len(),
            coded_mode(&y),
            y.len()
        );
        // Samples bricks: dump A's frames as planar GBR for `refined_probe`.
        if let Ok(dir) = std::env::var("BRICK_DUMP") {
            let (w, h) = (
                u32::from_le_bytes(x[8..12].try_into().unwrap()),
                u32::from_le_bytes(x[12..16].try_into().unwrap()),
            );
            let mut out = Vec::new();
            let mut frames = 0;
            let _ = vvf_container::coded::decode_samples_range(
                &x,
                0,
                u32::from_le_bytes(x[24..28].try_into().unwrap()),
                &limits,
                |_, f| {
                    frames += 1;
                    for c in [1usize, 2, 0] {
                        out.extend(f.iter().map(|p| p[c]));
                    }
                    Ok(())
                },
            );
            std::fs::write(format!("{dir}/brick-{n}.raw"), &out).unwrap();
            eprintln!("  dumped {w}x{h}x{frames}");
        }
    }
    let mut table: BTreeMap<(&str, &str), (u32, u64, u64)> = BTreeMap::new();
    for brick in 0..count {
        let x = a.brick_bytes(brick, &limits).expect("brick a");
        let y = b.brick_bytes(brick, &limits).expect("brick b");
        let e = table.entry((kind(&x), kind(&y))).or_default();
        e.0 += 1;
        e.1 += x.len() as u64;
        e.2 += y.len() as u64;
    }
    println!("kind_a\tkind_b\tbricks\tbytes_a\tbytes_b\tchange");
    for ((ka, kb), (n, x, y)) in table {
        println!(
            "{ka}\t{kb}\t{n}\t{x}\t{y}\t{:+.2}%",
            100.0 * (y as f64 / x as f64 - 1.0)
        );
    }
}
