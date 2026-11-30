// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
use std::{
    cell::{Cell, RefCell},
    io::{Read, Seek, SeekFrom},
    mem::size_of,
    rc::Rc,
};
use vvf_container::{
    hdls::{encode_hybrid, parse_hybrid},
    hdls_archive::open_hybrid_archive,
};
use vvf_core::{
    hdls::{DotSource, HybridField},
    Error, Gate, GateKind, Limits, Programme,
};
use vvf_decoder::{hdls::HybridDecoder, hdls_paged::PagedHybridDecoder, Rect};

#[derive(Clone)]
struct Source {
    data: Rc<RefCell<Vec<u8>>>,
    position: u64,
    bytes_read: Rc<Cell<usize>>,
    largest_read: Rc<Cell<usize>>,
    fail_reads: Rc<Cell<bool>>,
}
impl Source {
    fn new(data: Vec<u8>) -> Self {
        Self {
            data: Rc::new(RefCell::new(data)),
            position: 0,
            bytes_read: Rc::new(Cell::new(0)),
            largest_read: Rc::new(Cell::new(0)),
            fail_reads: Rc::new(Cell::new(false)),
        }
    }
}
impl Read for Source {
    fn read(&mut self, target: &mut [u8]) -> std::io::Result<usize> {
        if self.fail_reads.get() {
            return Err(std::io::Error::other("injected read failure"));
        }
        let bytes = self.data.borrow();
        let start = usize::try_from(self.position)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let n = target.len().min(bytes.len() - start);
        target[..n].copy_from_slice(&bytes[start..start + n]);
        self.position += n as u64;
        self.bytes_read.set(self.bytes_read.get() + n);
        self.largest_read.set(self.largest_read.get().max(n));
        Ok(n)
    }
}
impl Seek for Source {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let value = match from {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::Current(n) => i128::from(self.position) + i128::from(n),
            SeekFrom::End(n) => self.data.borrow().len() as i128 + i128::from(n),
        };
        self.position = u64::try_from(value)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(self.position)
    }
}

fn field(dynamic: bool) -> HybridField {
    let dots = (0..128)
        .map(|i| [i as u8, (i * 13) as u8, (i * 7) as u8])
        .collect::<Vec<_>>();
    let line_pixels = if dynamic {
        vec![2, 33, 66, 127]
    } else {
        vec![]
    };
    let pixels = line_pixels
        .iter()
        .map(|&p| {
            let reference = dots[p as usize];
            let kind = match p {
                2 => {
                    return vec![
                        Gate {
                            start: 0,
                            end: 2,
                            reference,
                            kind: GateKind::Constant,
                        },
                        Gate {
                            start: 2,
                            end: 4,
                            reference: [255; 3],
                            kind: GateKind::Constant,
                        },
                        Gate {
                            start: 4,
                            end: 6,
                            reference,
                            kind: GateKind::Constant,
                        },
                    ]
                }
                33 => GateKind::Linear { end: [255; 3] },
                66 => GateKind::PiecewiseLinear {
                    knots: vec![(0, reference), (2, [200; 3]), (5, [0; 3])],
                },
                _ => GateKind::Raw {
                    samples: vec![reference, [1; 3], [3; 3], [2; 3], [8; 3], [5; 3]],
                },
            };
            vec![Gate {
                start: 0,
                end: 6,
                reference,
                kind,
            }]
        })
        .collect();
    HybridField {
        width: 16,
        height: 8,
        timebase_num: 1,
        timebase_den: 24,
        frame_count: 6,
        dots,
        lines: if dynamic {
            Some(Programme {
                width: 4,
                height: 1,
                timebase_num: 1,
                timebase_den: 24,
                frame_count: 6,
                pixels,
            })
        } else {
            None
        },
        line_pixels,
    }
}
fn rect(pixel: usize) -> Rect {
    Rect {
        x: (pixel % 16) as u32,
        y: (pixel / 16) as u32,
        width: 1,
        height: 1,
    }
}
fn slot_bytes(pixels: usize) -> usize {
    pixels * 3 + size_of::<Option<usize>>() + size_of::<u64>()
}

#[test]
fn packed_and_paged_frames_regions_and_revelation_match_for_every_gate() {
    let limits = Limits::default();
    let source = field(true);
    let expected = HybridDecoder::new(source.clone(), limits).unwrap();
    let bytes = encode_hybrid(&source, &limits).unwrap();
    for budget in [slot_bytes(8), slot_bytes(8) * 8] {
        let archive = open_hybrid_archive(std::io::Cursor::new(&bytes), 8, &limits).unwrap();
        let mut decoder = PagedHybridDecoder::new(archive, budget, limits).unwrap();
        assert!(decoder.cache_bytes() <= budget);
        for tick in [5, 0, 3, 1, 4, 2] {
            assert_eq!(
                decoder.decode_frame(tick).unwrap(),
                expected.decode_frame(tick).unwrap()
            );
            for area in [
                Rect {
                    x: 3,
                    y: 1,
                    width: 11,
                    height: 6,
                },
                rect(127),
                rect(2),
            ] {
                assert_eq!(
                    decoder.decode_region(tick, area).unwrap(),
                    expected.decode_region(tick, area).unwrap()
                );
            }
        }
        let mut received = 0;
        decoder
            .decode_sequence_to_sink(0, 6, |tick, pixels| {
                assert_eq!(pixels, expected.decode_frame(tick)?.as_slice());
                received += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(received, 6);
    }
}

#[test]
fn lru_cache_reuses_and_evicts_without_historical_playback() {
    let limits = Limits::default();
    let encoded = encode_hybrid(&field(false), &limits).unwrap();
    let source = Source::new(encoded);
    let monitor = source.clone();
    let archive = open_hybrid_archive(source, 8, &limits).unwrap();
    let mut decoder = PagedHybridDecoder::new(archive, slot_bytes(8) * 2, limits).unwrap();
    monitor.bytes_read.set(0);
    for (pixel, hit, eviction) in [
        (0, false, false),
        (8, false, false),
        (0, true, false),
        (16, false, true),
        (0, true, false),
        (8, false, true),
    ] {
        decoder.decode_region(5, rect(pixel)).unwrap();
        let stats = decoder.stats();
        assert_eq!(stats.cache_hits, usize::from(hit));
        assert_eq!(stats.evictions, usize::from(eviction));
        assert_eq!(stats.source_bytes, if hit { 0 } else { 24 });
    }
    assert_eq!(monitor.bytes_read.get(), 4 * 24);
    decoder.evict_all();
    let value = decoder.decode_region(0, rect(0)).unwrap();
    assert_eq!(value, vec![field(false).dots[0]]);
    assert_eq!(decoder.stats().tile_loads, 1);
}

#[test]
fn regions_decode_when_the_whole_spatial_field_exceeds_residency() {
    let mut source = field(false);
    source.width = 256;
    source.height = 128;
    source.dots = (0..32_768)
        .map(|i| [i as u8, (i / 256) as u8, (i / 17) as u8])
        .collect();
    let bytes = encode_hybrid(&source, &Limits::default()).unwrap();
    let limits = Limits {
        max_output_bytes: 4096,
        ..Limits::default()
    };
    assert!(parse_hybrid(&bytes, &limits).is_err());
    let backing = Source::new(bytes);
    let monitor = backing.clone();
    let archive = open_hybrid_archive(backing, 64, &limits).unwrap();
    assert_eq!(archive.index().tile_checksums.len(), 512);
    assert!(monitor.largest_read.get() <= 768);
    let mut decoder = PagedHybridDecoder::new(archive, slot_bytes(64), limits).unwrap();
    assert!(decoder.resident_bytes() < 4096);
    monitor.bytes_read.set(0);
    let area = Rect {
        x: 250,
        y: 127,
        width: 6,
        height: 1,
    };
    assert_eq!(
        decoder.decode_region(5, area).unwrap(),
        source.dots[32_762..].to_vec()
    );
    assert_eq!(monitor.bytes_read.get(), 64 * 3);
    assert!(matches!(decoder.decode_frame(0), Err(Error::Limit(_))));
}

#[test]
fn backing_mutation_truncation_and_io_failure_never_poison_cache() {
    let limits = Limits::default();
    let bytes = encode_hybrid(&field(false), &limits).unwrap();
    let source = Source::new(bytes);
    let monitor = source.clone();
    let archive = open_hybrid_archive(source, 8, &limits).unwrap();
    let mut decoder = PagedHybridDecoder::new(archive, slot_bytes(8), limits).unwrap();
    decoder.decode_region(0, rect(0)).unwrap();
    let address = 40 + 8 * 3;
    monitor.data.borrow_mut()[address] ^= 1;
    for _ in 0..2 {
        assert!(matches!(
            decoder.decode_region(5, rect(8)),
            Err(Error::Invalid("HDLS backing tile changed"))
        ));
    }
    monitor.data.borrow_mut()[address] ^= 1;
    assert_eq!(
        decoder.decode_region(3, rect(8)).unwrap(),
        vec![field(false).dots[8]]
    );
    decoder.evict_all();
    monitor.fail_reads.set(true);
    assert!(matches!(
        decoder.decode_region(0, rect(8)),
        Err(Error::Io(_))
    ));
    monitor.fail_reads.set(false);
    assert_eq!(
        decoder.decode_region(0, rect(8)).unwrap(),
        vec![field(false).dots[8]]
    );
    monitor.data.borrow_mut().pop();
    decoder.evict_all();
    assert!(matches!(
        decoder.decode_region(0, rect(8)),
        Err(Error::Invalid("HDLS backing length changed"))
    ));
}

fn checksum(bytes: &mut [u8]) {
    let end = bytes.len() - 4;
    let mut crc = !0u32;
    for &b in &bytes[..end] {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    bytes[end..].copy_from_slice(&(!crc).to_le_bytes());
}

#[test]
fn archive_validation_matches_packed_parser_on_malformed_inputs() {
    let limits = Limits::default();
    let bytes = encode_hybrid(&field(true), &limits).unwrap();
    for end in 0..bytes.len() {
        assert!(open_hybrid_archive(std::io::Cursor::new(&bytes[..end]), 7, &limits).is_err());
    }
    for i in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[i] ^= 0x80;
        assert!(open_hybrid_archive(std::io::Cursor::new(&changed), 7, &limits).is_err());
        checksum(&mut changed);
        let packed = parse_hybrid(&changed, &limits);
        let archive = open_hybrid_archive(std::io::Cursor::new(&changed), 7, &limits);
        assert_eq!(packed.is_ok(), archive.is_ok(), "mutated byte {i}");
    }
}

#[test]
fn work_memory_queries_and_sink_failures_are_bounded() {
    let defaults = Limits::default();
    let bytes = encode_hybrid(&field(false), &defaults).unwrap();
    for tile_pixels in [0, 65_537, usize::MAX] {
        assert!(open_hybrid_archive(std::io::Cursor::new(&bytes), tile_pixels, &defaults).is_err());
    }
    for limits in [
        Limits {
            max_work: 1,
            ..defaults
        },
        Limits {
            max_output_bytes: 1,
            ..defaults
        },
        Limits {
            max_file_bytes: 1,
            ..defaults
        },
        Limits {
            max_pixels: 1,
            ..defaults
        },
    ] {
        assert!(open_hybrid_archive(std::io::Cursor::new(&bytes), 16, &limits).is_err());
    }
    let archive = open_hybrid_archive(std::io::Cursor::new(&bytes), 16, &defaults).unwrap();
    assert!(PagedHybridDecoder::new(archive, 0, defaults).is_err());
    let archive = open_hybrid_archive(std::io::Cursor::new(&bytes), 16, &defaults).unwrap();
    let mut decoder = PagedHybridDecoder::new(
        archive,
        slot_bytes(16) * 8,
        Limits {
            max_work: 1500,
            ..defaults
        },
    )
    .unwrap();
    assert!(decoder.decode_frame(0).is_ok());
    decoder.evict_all();
    let mut count = 0;
    assert!(matches!(
        decoder.decode_sequence_to_sink(0, 6, |_, _| {
            count += 1;
            Ok(())
        }),
        Err(Error::Limit(_))
    ));
    assert!(count > 0 && count < 6);
    assert!(decoder
        .decode_region(
            0,
            Rect {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1
            }
        )
        .is_err());
    assert!(decoder.decode_frame(6).is_err());
    assert!(decoder
        .decode_sequence_to_sink(1, 1, |_, _| Ok(()))
        .is_err());
    assert!(matches!(
        decoder.decode_sequence_to_sink(0, 6, |_, _| Err(Error::Io("sink stopped".into()))),
        Err(Error::Io(_))
    ));
}

#[test]
fn tile_size_is_independent_of_wire_layout_and_partial_tiles_reload() {
    let limits = Limits::default();
    let field = field(true);
    let expected = HybridDecoder::new(field.clone(), limits).unwrap();
    let bytes = encode_hybrid(&field, &limits).unwrap();
    for tile_pixels in [1, 7, 256, 65_536] {
        let mut archive =
            open_hybrid_archive(std::io::Cursor::new(&bytes), tile_pixels, &limits).unwrap();
        assert!(archive.read_tile(usize::MAX, &mut []).is_err());
        assert!(archive.read_tile(0, &mut []).is_err());
        let mut decoder =
            PagedHybridDecoder::new(archive, slot_bytes(tile_pixels.min(128)), limits).unwrap();
        assert_eq!(
            decoder.decode_frame(5).unwrap(),
            expected.decode_frame(5).unwrap()
        );
        decoder.evict_all();
        assert_eq!(
            decoder.decode_region(0, rect(127)).unwrap(),
            expected.decode_region(0, rect(127)).unwrap()
        );
    }
    assert_eq!(encode_hybrid(&field, &limits).unwrap(), bytes);
}
