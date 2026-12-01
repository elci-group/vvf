//! Retention and purge policy mechanics for durable distributed state.
//!
//! This module owns only the mechanics: age-expiry bounds, least-recently-used
//! eviction budgets and a bounded directory sweeper for journal files. The
//! semantics — what a namespace protects, which files are journals, what
//! counts as confidential media — belong to the callers that construct the
//! policies and the `keep` closures. Sweeping reads and removes plain files in
//! a single directory; it opens no sockets, treats file bytes as opaque, never
//! inspects or zeroizes file contents, and skips directories and symlinks.
//! Timestamps handled by callers are coordinator-local monotonic milliseconds
//! and are never persisted here.
use std::collections::BTreeSet;
use vvf_core::Error;

/// Retention rules a [`crate::cache::Cache`] applies to its entries. The
/// struct only carries the policy; choosing it is the caller's semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// Entries older than this many milliseconds expire. Nonzero.
    pub max_age_ms: u64,
    /// When set, entry values are overwritten with zeroes before every drop,
    /// eviction and purge. Best-effort only: no guarantee about swap, CPU
    /// caches, allocator reuse, or clones the caller already received.
    pub confidential: bool,
    /// Upper bound on eviction work per `retain` or `insert` call. Nonzero.
    pub max_evictions_per_cycle: usize,
}

impl RetentionPolicy {
    pub(crate) fn validate(self) -> Result<(), Error> {
        if self.max_age_ms == 0 || self.max_evictions_per_cycle == 0 {
            return Err(Error::Invalid("DX retention policy"));
        }
        Ok(())
    }
}

/// What one `retain` pass did: entries removed by age and by the LRU budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RetentionReport {
    pub expired: usize,
    pub evicted: usize,
}

/// What one bounded directory sweep did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SweepReport {
    pub examined: usize,
    pub removed: usize,
}

/// Bounded, deterministic sweep of one directory of journal-like files.
///
/// Only regular file entries whose name ends with `.<extension>` are
/// considered, in sorted file-name order; at most `max_entries` of them are
/// examined and at most `max_removals` removed per call. Examination stops as
/// soon as a cap is reached, entries beyond the caps are left untouched, and
/// the caller re-invokes so oversized directories converge across calls rather
/// than in one unbounded pass. Sorting the listing requires enumerating the
/// directory once; the caps bound the examination and removal work, which is
/// what callers must budget. `keep` receives the file name without its
/// extension and returns `true` to spare the file. Directories, symlinks and
/// non-UTF-8 names are skipped without examination. A missing or unreadable
/// directory, a failed listing or a failed removal aborts with the `Io`
/// error; nothing is zeroized because files are opaque bytes here.
pub fn sweep_directory(
    dir: &std::path::Path,
    extension: &str,
    max_entries: usize,
    max_removals: usize,
    keep: &mut dyn FnMut(&str) -> bool,
) -> Result<SweepReport, Error> {
    if extension.is_empty()
        || extension.starts_with('.')
        || extension.contains('/')
        || extension.contains('\\')
    {
        return Err(Error::Invalid("DX sweep extension"));
    }
    if max_entries == 0 || max_removals == 0 {
        return Err(Error::Invalid("DX sweep bounds"));
    }
    let suffix = format!(".{extension}");
    let mut candidates = BTreeSet::new();
    for entry in
        std::fs::read_dir(dir).map_err(|e| Error::Io(format!("DX sweep read {dir:?}: {e}")))?
    {
        let entry = entry.map_err(|e| Error::Io(format!("DX sweep list {dir:?}: {e}")))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(stem) = name.strip_suffix(&suffix) else {
            continue;
        };
        match entry.file_type() {
            Ok(file_type) if file_type.is_file() => {}
            Ok(_) => continue,
            Err(e) => return Err(Error::Io(format!("DX sweep type {name}: {e}"))),
        }
        candidates.insert((name.clone(), stem.to_owned()));
    }
    let mut report = SweepReport {
        examined: 0,
        removed: 0,
    };
    for (name, stem) in candidates {
        if report.examined >= max_entries || report.removed >= max_removals {
            break;
        }
        report.examined += 1;
        if keep(&stem) {
            continue;
        }
        std::fs::remove_file(dir.join(&name))
            .map_err(|e| Error::Io(format!("DX sweep remove {name}: {e}")))?;
        report.removed += 1;
    }
    Ok(report)
}
