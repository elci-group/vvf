#![cfg(feature = "distributed")]
//! Durable-state integration over real compiled bricks: coordinator crash,
//! recovery from the checkpoint journal, cache rehydration against recorded
//! digests, cross-job cache reuse, retention expiry, and a torn journal tail.
//! The fault model is a coordinator restart: lease and result-store state is
//! lost while the journal file and the (simulated, separately resident) cache
//! node survive. No sockets.
use std::collections::BTreeMap;
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use vvf_compiler::{
    tiled::{compile_brick, encode_tiled, tile_video, verify_brick},
    SceneCompileOptions,
};
use vvf_container::tiled::{TiledFile, TiledWriter};
use vvf_core::{tiled::TilePlan, Limits, Video};
use vvf_decoder::tiled::TiledDecoder;
use vvf_execution::{
    cache::{derive_key, Cache, CacheKey, CacheLimits, Fidelity, Namespace, OperationId},
    checkpoint::CheckpointRecord,
    distributed::{TaskBoundary, TaskGraph},
    journal::{Journal, JournalLimits},
    leases::{JobId, LeaseCoordinator},
    recovery::{recover_job, restore_coordinator},
    result_store::ResultStore,
    retention::{sweep_directory, RetentionPolicy, SweepReport},
};

static TEMPORIES: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(name: &str) -> std::path::PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "vvf-dx-durable-{}-{}-{name}",
        std::process::id(),
        TEMPORIES.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn graph(brick_count: usize) -> TaskGraph {
    TaskGraph::new(
        (0..brick_count)
            .map(|i| TaskBoundary {
                id: i as u64,
                dependencies: vec![],
                canonical_position: i as u32,
                memory_bytes: 1 << 20,
                compute_units: 1,
            })
            .collect(),
        brick_count,
        0,
    )
    .unwrap()
}

fn journal_limits(bricks: usize) -> JournalLimits {
    let records = bricks + 2;
    JournalLimits::new(records, 128, records * 128 + 256).unwrap()
}

fn cache_policy(bricks: usize) -> (CacheLimits, RetentionPolicy) {
    (
        CacheLimits {
            max_entries: bricks * 2,
            max_value_bytes: 1 << 20,
            max_total_bytes: bricks * 2 * (1 << 20),
        },
        RetentionPolicy {
            max_age_ms: 1_000,
            confidential: false,
            max_evictions_per_cycle: bricks * 2,
        },
    )
}

fn namespace() -> Namespace {
    Namespace(*b"dx-durable-test!")
}

/// Content address of one brick: its exact samples under the operation,
/// geometry, timebase and fidelity contract. Deliberately free of job and
/// position identity so identical content is reusable across jobs.
fn brick_key(samples: &Video) -> CacheKey {
    let inputs = [sample_digest(samples)];
    let width = samples.width.to_be_bytes();
    let height = samples.height.to_be_bytes();
    let frames = (samples.frames.len() as u32).to_be_bytes();
    let num = samples.timebase_num.to_be_bytes();
    let den = samples.timebase_den.to_be_bytes();
    let parameters = [
        width.as_slice(),
        height.as_slice(),
        frames.as_slice(),
        num.as_slice(),
        den.as_slice(),
    ];
    derive_key(
        &namespace(),
        OperationId {
            name: "dx.brick-encode",
            version: 1,
        },
        &inputs,
        &parameters,
        Fidelity {
            max_error: 0,
            lossless: true,
            profile_tag: 0,
        },
    )
    .unwrap()
}

fn sample_digest(video: &Video) -> [u8; 32] {
    let mut hash = vvf_verify::sha256::Sha256::default();
    for frame in &video.frames {
        for pixel in frame {
            hash.update(pixel);
        }
    }
    hash.finish()
}

fn payload_digest(bytes: &[u8]) -> [u8; 32] {
    let mut hash = vvf_verify::sha256::Sha256::default();
    hash.update(bytes);
    hash.finish()
}

/// One fixture's scene: video, brick plan and codec limits, threaded through
/// the job runner so no function needs the whole parameter list.
struct Scene<'a> {
    video: &'a Video,
    plan: &'a TilePlan,
    limits: Limits,
}

fn brick_samples(scene: &Scene, task: u64) -> Video {
    let (tile, window) = scene.plan.brick(task as usize);
    let (start, end) = scene.plan.window(window);
    tile_video(
        &scene.video.frames[start as usize..end as usize],
        scene.video.width,
        scene.plan.tile(tile),
        scene.video.timebase_num,
        scene.video.timebase_den,
        &scene.limits,
    )
    .unwrap()
}

/// Returns verified canonical bytes for one brick: cache hit when the
/// content is already known (verified again against its samples), a real
/// compilation otherwise.
fn obtain_brick(
    scene: &Scene,
    task: u64,
    cache: &mut Cache,
    side: &mut BTreeMap<CacheKey, Vec<u8>>,
    now: u64,
    compiles: &mut usize,
) -> Vec<u8> {
    let samples = brick_samples(scene, task);
    let key = brick_key(&samples);
    // Client cache first, then the shared cache node.
    let cached = cache
        .get(&key, now)
        .unwrap()
        .or_else(|| side.get(&key).cloned());
    if let Some(bytes) = cached {
        verify_brick(&bytes, &samples, 0, &scene.limits).unwrap();
        cache.insert(key, namespace(), bytes.clone(), now).unwrap();
        return bytes;
    }
    let bytes = compile_brick(&samples, &SceneCompileOptions::default(), &scene.limits).unwrap();
    verify_brick(&bytes, &samples, 0, &scene.limits).unwrap();
    *compiles += 1;
    side.entry(key).or_insert_with(|| bytes.clone());
    cache.insert(key, namespace(), bytes.clone(), now).unwrap();
    bytes
}

/// One job run against one journal and cache node. When `crash_after` is
/// below the brick count, the coordinator (leases, result store, embedded
/// cache client) is dropped after that wave and the job resumes from the
/// journal plus the surviving cache node. Returns the assembled file.
fn run_job(
    scene: &Scene,
    job: JobId,
    journal_path: &std::path::Path,
    side: &mut BTreeMap<CacheKey, Vec<u8>>,
    crash_after: usize,
    now: u64,
    compiles: &mut usize,
) -> Vec<u8> {
    let bricks = scene.plan.brick_count();
    let (cache_limits, policy) = cache_policy(bricks);
    let mut accepted = 0usize;
    {
        let mut journal = Journal::create(journal_path, journal_limits(bricks)).unwrap();
        journal
            .append(&CheckpointRecord::JobOpened { job }.encode())
            .unwrap();
        let mut cache = Cache::new(cache_limits, policy, now).unwrap();
        let phase_graph = graph(bricks);
        let mut active = LeaseCoordinator::new(&phase_graph, job, 100, now).unwrap();
        let mut results = ResultStore::new(
            graph(bricks).canonical_order(),
            bricks,
            1 << 20,
            bricks * (1 << 20),
        )
        .unwrap();
        for task in active.ready(now).unwrap() {
            let bytes = obtain_brick(scene, task, &mut cache, side, now, compiles);
            let lease = active.reserve(task, [3; 16], 100, now).unwrap();
            let assignment = lease.assignment;
            journal
                .append(
                    &CheckpointRecord::TaskVerified {
                        job,
                        task,
                        worker: assignment.worker,
                        attempt: assignment.attempt,
                        result_digest: payload_digest(&bytes),
                    }
                    .encode(),
                )
                .unwrap();
            // The transactional acceptance commits lease completion and
            // result retention together; `false` would mean a duplicate.
            assert!(results
                .accept_result(&mut active, assignment, now, bytes)
                .unwrap());
            accepted += 1;
            if accepted >= crash_after {
                break;
            }
        }
        // The coordinator dies here. The journal file and the cache node
        // (`side`) survive; every in-memory state above is dropped.
    }

    // Restart: rebuild facts from the journal, rehydrate verified results
    // from the surviving cache node against their recorded digests.
    let mut journal = Journal::open_existing(journal_path, journal_limits(bricks)).unwrap();
    let restart_graph = graph(bricks);
    let recovered = recover_job(&journal, &restart_graph, job).unwrap();
    let restored = recovered.verified.len();
    assert_eq!(restored, accepted.min(crash_after));
    let mut active = LeaseCoordinator::new(&restart_graph, job, 100, now).unwrap();
    assert_eq!(
        restore_coordinator(&mut active, &recovered).unwrap(),
        restored
    );
    // Restored work is not dispatchable, and its acceptance is idempotent.
    let first = recovered.verified[0].assignment;
    assert!(active.reserve(first.task, [4; 16], 100, now).is_err());
    assert!(!active.accept_verified(first, now).unwrap());

    let mut cache = Cache::new(cache_limits, policy, now).unwrap();
    let mut results = ResultStore::new(
        graph(bricks).canonical_order(),
        bricks,
        1 << 20,
        bricks * (1 << 20),
    )
    .unwrap();
    for result in &recovered.verified {
        let samples = brick_samples(scene, result.assignment.task);
        let key = brick_key(&samples);
        let bytes = side.get(&key).expect("surviving cache node").clone();
        assert_eq!(payload_digest(&bytes), result.result_digest);
        cache.insert(key, namespace(), bytes.clone(), now).unwrap();
        // A duplicate acceptance retains the rehydrated bytes without
        // producing a second output.
        assert!(!results
            .accept_result(&mut active, result.assignment, now, bytes)
            .unwrap());
    }

    // Remaining bricks run normally against the same journal and cache.
    for task in active.ready(now).unwrap() {
        let bytes = obtain_brick(scene, task, &mut cache, side, now, compiles);
        let lease = active.reserve(task, [3; 16], 100, now).unwrap();
        let assignment = lease.assignment;
        journal
            .append(
                &CheckpointRecord::TaskVerified {
                    job,
                    task,
                    worker: assignment.worker,
                    attempt: assignment.attempt,
                    result_digest: payload_digest(&bytes),
                }
                .encode(),
            )
            .unwrap();
        assert!(results
            .accept_result(&mut active, assignment, now, bytes)
            .unwrap());
    }
    journal
        .append(&CheckpointRecord::JobClosed { job }.encode())
        .unwrap();
    assert!(active.is_complete());

    let mut writer = TiledWriter::new(
        Vec::new(),
        *scene.plan,
        scene.video.timebase_num,
        scene.video.timebase_den,
        &scene.limits,
    )
    .unwrap();
    while let Some((_, bytes)) = results.pop_next() {
        writer.append_brick(&bytes).unwrap();
    }
    assert!(results.is_drained());
    writer.finish().unwrap()
}

#[test]
fn crash_recovery_rehydrates_cached_bricks_into_identical_output() {
    for fixture in ["static", "cut"] {
        let limits = Limits::default();
        let video = vvf_verify::synthetic(fixture).unwrap();
        let plan = TilePlan::new(
            video.width,
            video.height,
            video.frames.len() as u32,
            video.width.div_ceil(2),
            video.height.div_ceil(2),
            (video.frames.len() as u32).div_ceil(2),
            &limits,
        )
        .unwrap();
        let scene = Scene {
            video: &video,
            plan: &plan,
            limits,
        };
        let directory = temp_dir(fixture);
        let job = [9; 16];
        let mut side = BTreeMap::new();
        let mut compiles = 0usize;
        let crashed = run_job(
            &scene,
            job,
            &directory.join("job.journal"),
            &mut side,
            2,
            0,
            &mut compiles,
        );
        assert!(
            compiles <= plan.brick_count(),
            "cache reuse must never increase compilations"
        );
        let plain = run_job(
            &scene,
            job,
            &directory.join("plain.journal"),
            &mut BTreeMap::new(),
            plan.brick_count(),
            0,
            &mut compiles,
        );
        let baseline =
            encode_tiled(&video, &plan, &SceneCompileOptions::default(), &limits).unwrap();
        assert_eq!(crashed, baseline, "crashed run must be byte-identical");
        assert_eq!(plain, baseline, "uninterrupted run must be byte-identical");
        let source = TiledFile::open(Cursor::new(&crashed), &limits).unwrap();
        let output = TiledDecoder::new(source, limits)
            .unwrap()
            .decode_sequence(0, plan.frame_count)
            .unwrap();
        assert_eq!(output.frames, video.frames);

        // Retention expiry over a restarted cache client.
        let (cache_limits, policy) = cache_policy(plan.brick_count());
        let mut cache = Cache::new(cache_limits, policy, 0).unwrap();
        for (key, bytes) in &side {
            cache.insert(*key, namespace(), bytes.clone(), 0).unwrap();
        }
        let report = cache.retain(1_000).unwrap();
        assert_eq!(report.expired, side.len());
        assert_eq!(cache.stats().entries, 0);
        std::fs::remove_dir_all(&directory).ok();
    }
}

#[test]
fn identical_brick_content_is_reused_across_and_within_jobs() {
    let limits = Limits::default();
    let video = vvf_verify::synthetic("static").unwrap();
    let plan = TilePlan::new(
        video.width,
        video.height,
        video.frames.len() as u32,
        video.width.div_ceil(2),
        video.height.div_ceil(2),
        (video.frames.len() as u32).div_ceil(2),
        &limits,
    )
    .unwrap();
    let directory = temp_dir("reuse");
    let scene = Scene {
        video: &video,
        plan: &plan,
        limits,
    };
    let mut side = BTreeMap::new();
    let mut first_compiles = 0usize;
    let first = run_job(
        &scene,
        [1; 16],
        &directory.join("first.journal"),
        &mut side,
        plan.brick_count(),
        0,
        &mut first_compiles,
    );
    let mut second_compiles = 0usize;
    let second = run_job(
        &scene,
        [2; 16],
        &directory.join("second.journal"),
        &mut side,
        plan.brick_count(),
        0,
        &mut second_compiles,
    );
    let baseline = encode_tiled(&video, &plan, &SceneCompileOptions::default(), &limits).unwrap();
    assert_eq!(first, baseline);
    assert_eq!(second, baseline);
    assert!(
        second_compiles < first_compiles,
        "a shared cache must skip recompilation of identical content"
    );
    std::fs::remove_dir_all(&directory).ok();
}

#[test]
fn torn_checkpoint_tail_is_truncated_and_prefix_recovers() {
    let directory = temp_dir("torn");
    let path = directory.join("job.journal");
    let bricks = 2usize;
    let job = [7; 16];
    let mut journal = Journal::create(&path, journal_limits(bricks)).unwrap();
    journal
        .append(&CheckpointRecord::JobOpened { job }.encode())
        .unwrap();
    for task in 0..2u64 {
        journal
            .append(
                &CheckpointRecord::TaskVerified {
                    job,
                    task,
                    worker: [3; 16],
                    attempt: 1,
                    result_digest: [task as u8; 32],
                }
                .encode(),
            )
            .unwrap();
    }
    let intact = std::fs::metadata(&path).unwrap().len();
    // Corrupt one payload byte inside the last record: its digest no longer
    // matches, so the record is discarded on the next open.
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::End(-5)).unwrap();
    file.write_all(&[0x5a]).unwrap();
    drop(file);

    let journal = Journal::open_existing(&path, journal_limits(bricks)).unwrap();
    assert_eq!(journal.record_count(), 2);
    let recovered = recover_job(&journal, &graph(bricks), job).unwrap();
    assert_eq!(recovered.verified.len(), 1);
    assert!(!recovered.closed);
    // A second corruption drops the now-last record, leaving only the opener.
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    file.seek(SeekFrom::Start(len - 5)).unwrap();
    file.write_all(&[0xa5]).unwrap();
    drop(file);
    let journal = Journal::open_existing(&path, journal_limits(bricks)).unwrap();
    assert_eq!(journal.record_count(), 1);
    let recovered = recover_job(&journal, &graph(bricks), job).unwrap();
    assert_eq!(recovered.verified.len(), 0);
    assert!(std::fs::metadata(&path).unwrap().len() < intact);
    journal.discard().unwrap();
    assert!(!path.exists());
    std::fs::remove_dir_all(&directory).ok();
}

#[test]
fn retention_sweep_bounds_journal_retention() {
    let directory = temp_dir("sweep");
    for name in ["alpha", "beta", "gamma"] {
        std::fs::write(directory.join(format!("{name}.journal")), b"").unwrap();
    }
    std::fs::write(directory.join("notes.txt"), b"keep").unwrap();
    std::fs::create_dir(directory.join("delta.journal")).unwrap();
    let mut keep = |name: &str| name == "alpha";
    let SweepReport { examined, removed } =
        sweep_directory(&directory, "journal", 16, 1, &mut keep).unwrap();
    assert_eq!(
        (examined, removed),
        (2, 1),
        "the removal budget stops examination right after beta"
    );
    assert!(!directory.join("beta.journal").exists());
    let SweepReport { examined, removed } =
        sweep_directory(&directory, "journal", 16, 16, &mut keep).unwrap();
    assert_eq!(
        (examined, removed),
        (2, 1),
        "gamma goes; alpha and notes.txt stay"
    );
    assert!(directory.join("alpha.journal").exists());
    assert!(directory.join("notes.txt").exists());
    let report = sweep_directory(&directory, "journal", 2, 16, &mut |_| false).unwrap();
    assert_eq!(
        (report.examined, report.removed),
        (1, 1),
        "alpha alone remains and the examination cap is not crossed"
    );
    assert!(sweep_directory(&directory, "journal", 0, 1, &mut |_| true).is_err());
    assert!(sweep_directory(&directory.join("missing"), "journal", 1, 1, &mut |_| true).is_err());
    std::fs::remove_dir_all(&directory).ok();
}
