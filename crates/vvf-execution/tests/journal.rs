#![cfg(feature = "distributed")]
use std::fs::OpenOptions;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use vvf_core::Error;
use vvf_execution::journal::{Journal, JournalLimits};

const MAGIC: &[u8; 8] = b"VVFJRNL1";
const FRAME_OVERHEAD: usize = 4 + 32;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vvf-dx-journal-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn frame_len(record: &[u8]) -> usize {
    FRAME_OVERHEAD + record.len()
}

fn file_len_after(records: &[&[u8]]) -> u64 {
    (MAGIC.len()
        + records
            .iter()
            .map(|record| frame_len(record))
            .sum::<usize>()) as u64
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

fn write_raw(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(bytes).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn roundtrip_replay_includes_zero_length_record() {
    let dir = temp_dir("roundtrip");
    let path = dir.join("journal.log");
    let limits = JournalLimits::new(8, 64, 8 + 8 * (FRAME_OVERHEAD + 64)).unwrap();
    let mut journal = Journal::create(&path, limits).unwrap();
    assert_eq!(journal.record_count(), 0);
    let records: Vec<Vec<u8>> = vec![b"alpha".to_vec(), Vec::new(), vec![7; 64]];
    for record in &records {
        journal.append(record).unwrap();
    }
    assert_eq!(journal.record_count(), 3);
    assert_eq!(journal.replay().unwrap(), records);
    assert_eq!(file_len(&path), file_len_after(&[b"alpha", &[], &[7; 64]]));
    journal.discard().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reopen_replays_identical_payloads_and_accumulates() {
    let dir = temp_dir("reopen");
    let path = dir.join("journal.log");
    let limits = JournalLimits::new(16, 32, 8 + 16 * (FRAME_OVERHEAD + 32)).unwrap();
    let mut journal = Journal::create(&path, limits).unwrap();
    journal.append(b"one").unwrap();
    journal.append(b"").unwrap();
    journal.append(b"two").unwrap();
    drop(journal);

    let mut journal = Journal::open_existing(&path, limits).unwrap();
    assert_eq!(
        journal.replay().unwrap(),
        vec![b"one".to_vec(), Vec::new(), b"two".to_vec()]
    );
    journal.append(b"three").unwrap();
    drop(journal);

    let journal = Journal::open_existing(&path, limits).unwrap();
    assert_eq!(journal.record_count(), 4);
    assert_eq!(
        journal.replay().unwrap(),
        vec![
            b"one".to_vec(),
            Vec::new(),
            b"two".to_vec(),
            b"three".to_vec()
        ]
    );
    journal.discard().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn torn_tail_truncates_to_last_good_frame() {
    let dir = temp_dir("torn");
    let path = dir.join("journal.log");
    let limits = JournalLimits::new(8, 64, 8 + 8 * (FRAME_OVERHEAD + 64)).unwrap();
    let mut journal = Journal::create(&path, limits).unwrap();
    journal.append(b"first").unwrap();
    journal.append(b"second").unwrap();
    drop(journal);

    let good_len = file_len(&path);
    write_raw(&path, &(200u32).to_be_bytes());
    write_raw(&path, &[0xAA; 10]);
    assert_eq!(file_len(&path), good_len + 14);

    let mut journal = Journal::open_existing(&path, limits).unwrap();
    assert_eq!(
        journal.replay().unwrap(),
        vec![b"first".to_vec(), b"second".to_vec()]
    );
    assert_eq!(journal.record_count(), 2);
    assert_eq!(file_len(&path), good_len);
    journal.append(b"third").unwrap();
    assert_eq!(
        journal.replay().unwrap(),
        vec![b"first".to_vec(), b"second".to_vec(), b"third".to_vec()]
    );
    journal.discard().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupted_payload_drops_last_record_on_reopen() {
    let dir = temp_dir("corrupt");
    let path = dir.join("journal.log");
    let limits = JournalLimits::new(8, 64, 8 + 8 * (FRAME_OVERHEAD + 64)).unwrap();
    let mut journal = Journal::create(&path, limits).unwrap();
    journal.append(b"keep-a").unwrap();
    journal.append(b"keep-b").unwrap();
    journal.append(b"lost").unwrap();
    drop(journal);

    let good_len = file_len_after(&[b"keep-a", b"keep-b", b"lost"]);
    let prefix = (MAGIC.len() + frame_len(b"keep-a") + frame_len(b"keep-b")) as u64;
    let mut file = OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(std::io::SeekFrom::Start(prefix + FRAME_OVERHEAD as u64))
        .unwrap();
    file.write_all(&[0xFF]).unwrap();
    file.sync_all().unwrap();
    drop(file);
    assert_eq!(file_len(&path), good_len);

    let journal = Journal::open_existing(&path, limits).unwrap();
    assert_eq!(
        journal.replay().unwrap(),
        vec![b"keep-a".to_vec(), b"keep-b".to_vec()]
    );
    assert_eq!(journal.record_count(), 2);
    assert_eq!(file_len(&path), prefix);
    journal.discard().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn append_bounds_reject_without_mutating_journal() {
    let dir = temp_dir("bounds");
    let path = dir.join("count.log");
    let limits = JournalLimits::new(1, 64, 8 + FRAME_OVERHEAD + 64).unwrap();
    let mut journal = Journal::create(&path, limits).unwrap();
    journal.append(b"solo").unwrap();
    assert!(matches!(
        journal.append(b"second"),
        Err(Error::Limit("DX journal records"))
    ));
    assert_eq!(journal.record_count(), 1);
    assert_eq!(journal.replay().unwrap(), vec![b"solo".to_vec()]);
    assert_eq!(file_len(&path), file_len_after(&[b"solo"]));
    drop(journal);

    let path = dir.join("record-bytes.log");
    let limits = JournalLimits::new(4, 4, 8 + 4 * (FRAME_OVERHEAD + 4)).unwrap();
    let mut journal = Journal::create(&path, limits).unwrap();
    assert!(matches!(
        journal.append(&[1; 5]),
        Err(Error::Limit("DX journal record bytes"))
    ));
    assert_eq!(journal.record_count(), 0);
    assert!(journal.replay().unwrap().is_empty());
    drop(journal);

    let path = dir.join("file-bytes.log");
    let limits = JournalLimits::new(2, 8, file_len_after(&[&[0; 8]]) as usize).unwrap();
    let mut journal = Journal::create(&path, limits).unwrap();
    journal.append(&[0; 8]).unwrap();
    assert!(matches!(
        journal.append(&[0; 8]),
        Err(Error::Limit("DX journal file bytes"))
    ));
    assert_eq!(journal.record_count(), 1);
    assert_eq!(file_len(&path), file_len_after(&[&[0; 8]]));
    journal.discard().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn create_existing_wrong_magic_and_empty_file_recovery() {
    let dir = temp_dir("open-errors");
    let path = dir.join("occupied.log");
    let limits = JournalLimits::new(4, 32, 8 + 4 * (FRAME_OVERHEAD + 32)).unwrap();
    let journal = Journal::create(&path, limits).unwrap();
    assert!(Journal::create(&path, limits).is_err());
    drop(journal);
    std::fs::remove_file(&path).unwrap();

    let path = dir.join("garbage.log");
    std::fs::write(&path, b"not a journal at all").unwrap();
    assert!(matches!(
        Journal::open_existing(&path, limits),
        Err(Error::Invalid("DX journal magic"))
    ));

    let path = dir.join("empty.log");
    std::fs::write(&path, b"").unwrap();
    let mut journal = Journal::open_existing(&path, limits).unwrap();
    assert_eq!(file_len(&path), 8);
    journal.append(b"after-crash").unwrap();
    assert_eq!(journal.replay().unwrap(), vec![b"after-crash".to_vec()]);
    journal.discard().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn limits_validation_rejects_zero_and_unfittable_bounds() {
    assert!(JournalLimits::new(0, 64, 4096).is_err());
    assert!(JournalLimits::new(1, 0, 4096).is_err());
    assert!(JournalLimits::new(1, 64, 0).is_err());
    assert!(JournalLimits::new(1, u32::MAX as usize + 1, usize::MAX).is_err());
    assert!(JournalLimits::new(1, usize::MAX, usize::MAX).is_err());
    assert_eq!(
        JournalLimits::new(1, 100, 8 + FRAME_OVERHEAD + 99),
        Err(Error::Invalid("DX journal file bytes"))
    );
    assert!(JournalLimits::new(1, 100, 8 + FRAME_OVERHEAD + 100).is_ok());
}
