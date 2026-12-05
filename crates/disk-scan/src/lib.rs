//! Disk usage scanning: a parallel directory walker, its compacted node tree,
//! and volume discovery. No UI toolkits in here so both desktop front ends can
//! share it.

pub mod cache;
pub mod drives;
pub mod dupes;
pub mod filter;
pub mod index;
pub mod scanner;

pub use cache::{HistoryPoint, ScanMeta, Snapshot};
pub use drives::{list as list_drives, DriveInfo};
pub use dupes::{find as find_duplicates, DupGroup, DuplicateScan};
pub use filter::Excludes;
pub use index::{
    Ages, Bucket, Buckets, Category, DirHit, ExtHit, FileHit, ScanIndex, SizeHist, AGE_OLDER,
    AGE_SLOTS, AGE_UNKNOWN, AGE_YEARS, SIZE_LABELS, SIZE_SLOTS, TOP_EXTS,
};
pub use scanner::{
    scan, scan_indexed, scan_indexed_with_options, scan_pausable, scan_pausable_indexed,
    scan_pausable_indexed_with_options, scan_pausable_with_options, scan_with_options, summarize,
    to_dto, walk_threads, NodeDto, RawNode, ScanCounters, ScanOptions, EMPTY_DIRS, TOP_DIRS,
};
