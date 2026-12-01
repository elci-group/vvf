#![cfg(feature = "distributed")]
use std::fs;
use std::path::PathBuf;
use vvf_core::Error;
use vvf_execution::retention::{sweep_directory, SweepReport};

fn temp_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("vvf-dx-retention-{}-{name}", std::process::id()))
}

/// Temp directory with best-effort cleanup on drop and before creation, so
/// reruns never inherit stale entries.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path = temp_dir(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn touch(&self, name: &str) {
        fs::write(self.0.join(name), b"opaque journal bytes").unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn sweep_arguments_are_validated_before_the_filesystem() {
    let missing = temp_dir("validation-missing");
    let mut keep = |_: &str| true;
    assert_eq!(
        sweep_directory(&missing, "", 8, 8, &mut keep),
        Err(Error::Invalid("DX sweep extension"))
    );
    assert_eq!(
        sweep_directory(&missing, ".journal", 8, 8, &mut keep),
        Err(Error::Invalid("DX sweep extension"))
    );
    assert_eq!(
        sweep_directory(&missing, "a/b", 8, 8, &mut keep),
        Err(Error::Invalid("DX sweep extension"))
    );
    assert_eq!(
        sweep_directory(&missing, "a\\b", 8, 8, &mut keep),
        Err(Error::Invalid("DX sweep extension"))
    );
    assert_eq!(
        sweep_directory(&missing, "journal", 0, 8, &mut keep),
        Err(Error::Invalid("DX sweep bounds"))
    );
    assert_eq!(
        sweep_directory(&missing, "journal", 8, 0, &mut keep),
        Err(Error::Invalid("DX sweep bounds"))
    );
}

#[test]
fn missing_directory_is_an_io_error() {
    let dir = temp_dir("missing-dir");
    let mut calls = 0;
    let mut keep = |_: &str| {
        calls += 1;
        true
    };
    let error = sweep_directory(&dir, "journal", 8, 8, &mut keep).unwrap_err();
    assert!(matches!(error, Error::Io(_)), "got {error:?}");
    assert_eq!(calls, 0, "keep is never invoked");
}

#[test]
fn sweep_removes_rejected_files_in_sorted_order_and_skips_others() {
    let dir = Dir::new("sorted");
    dir.touch("b.journal");
    dir.touch("a.journal");
    dir.touch("c.journal");
    dir.touch("other.txt");
    dir.touch("d.journal.tmp");
    fs::create_dir_all(dir.0.join("subdir.journal")).unwrap();
    fs::create_dir_all(dir.0.join("subdir")).unwrap();

    let mut seen = Vec::new();
    let mut keep = |stem: &str| {
        seen.push(stem.to_owned());
        stem == "b"
    };
    let report = sweep_directory(&dir.0, "journal", 8, 8, &mut keep).unwrap();
    assert_eq!(
        report,
        SweepReport {
            examined: 3,
            removed: 2
        }
    );
    assert_eq!(
        seen,
        ["a", "b", "c"],
        "sorted file-name order, stem passed without extension"
    );
    for kept in ["b.journal", "other.txt", "d.journal.tmp"] {
        assert!(dir.0.join(kept).exists(), "{kept} survives");
    }
    assert!(dir.0.join("subdir").is_dir());
    assert!(
        dir.0.join("subdir.journal").is_dir(),
        "non-file entries are skipped even with the extension"
    );
    assert!(!dir.0.join("a.journal").exists());
    assert!(!dir.0.join("c.journal").exists());
}

#[test]
fn examination_cap_leaves_the_rest_for_the_next_call() {
    let dir = Dir::new("entry-cap");
    for name in ["a", "b", "c", "d", "e"] {
        dir.touch(&format!("{name}.journal"));
    }
    let mut keep = |_: &str| false;
    let report = sweep_directory(&dir.0, "journal", 3, 10, &mut keep).unwrap();
    assert_eq!(
        report,
        SweepReport {
            examined: 3,
            removed: 3
        }
    );
    for gone in ["a", "b", "c"] {
        assert!(!dir.0.join(format!("{gone}.journal")).exists());
    }
    for left in ["d", "e"] {
        assert!(dir.0.join(format!("{left}.journal")).exists());
    }

    let report = sweep_directory(&dir.0, "journal", 10, 10, &mut keep).unwrap();
    assert_eq!(
        report,
        SweepReport {
            examined: 2,
            removed: 2
        }
    );
    assert_eq!(
        fs::read_dir(&dir.0).unwrap().count(),
        0,
        "sweeping converges across re-invocations"
    );
}

#[test]
fn removal_budget_stops_between_calls() {
    let dir = Dir::new("removal-cap");
    for name in ["a", "b", "c", "d", "e"] {
        dir.touch(&format!("{name}.journal"));
    }
    let mut keep = |_: &str| false;
    let report = sweep_directory(&dir.0, "journal", 10, 2, &mut keep).unwrap();
    assert_eq!(
        report,
        SweepReport {
            examined: 2,
            removed: 2
        }
    );
    for left in ["c", "d", "e"] {
        assert!(dir.0.join(format!("{left}.journal")).exists());
    }

    let report = sweep_directory(&dir.0, "journal", 10, 10, &mut keep).unwrap();
    assert_eq!(
        report,
        SweepReport {
            examined: 3,
            removed: 3
        }
    );
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}
