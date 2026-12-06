//! Whole-scan file index.
//!
//! The compacted tree keeps folders and the handful of files that are drawn as
//! arcs. The app also needs the files the tree throws away, so the walker feeds
//! this index as it goes: no second pass, no extra `stat`.
//!
//! Three lists come out of it:
//!
//! * `files` — the [`TOP_FILES`] biggest files anywhere under the root, for the
//!   "Largest files" view;
//! * `big` — the [`BIG_FILES`] biggest files at or above [`BIG_FLOOR`], the
//!   candidate set for duplicate detection;
//! * `exts` — the [`TOP_EXTS`] biggest file extensions by bytes, for the type
//!   breakdown, so the view can say "video" *and* "mkv".
//!
//! Together with a per-category byte/file count over *every* file, that is
//! enough for a type breakdown without walking the tree again.
//!
//! A file only gets a `FileHit` (and therefore an allocated path) when it beats
//! a list's floor. The floors start at zero and rise as lists fill, so a volume
//! with millions of files still pays a path copy only for the few that can
//! matter. Extension totals go the other way: they cover every file, but the
//! key is a packed `u64`, so a directory listing can count them without
//! allocating a string per file.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::scanner::display_path;

/// How many of the biggest files are kept for the file list.
pub const TOP_FILES: usize = 20_000;
/// How many large files are kept as duplicate candidates.
pub const BIG_FILES: usize = 60_000;
/// Files at or above this size are considered for duplicate detection.
pub const BIG_FLOOR: u64 = 1024 * 1024;
/// How many extension totals are kept for the type breakdown.
pub const TOP_EXTS: usize = 600;

/// File kinds the breakdown groups by. The order is the order the view lists
/// them in before it sorts by size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Documents,
    Images,
    Video,
    Audio,
    Archives,
    Installers,
    Code,
    DiskImages,
    Backups,
    Fonts,
    Other,
}

impl Category {
    pub const ALL: [Category; 11] = [
        Category::Documents,
        Category::Images,
        Category::Video,
        Category::Audio,
        Category::Archives,
        Category::Installers,
        Category::Code,
        Category::DiskImages,
        Category::Backups,
        Category::Fonts,
        Category::Other,
    ];

    /// Title shown in the breakdown.
    pub fn label(self) -> &'static str {
        match self {
            Category::Documents => "Documents",
            Category::Images => "Images",
            Category::Video => "Video",
            Category::Audio => "Audio",
            Category::Archives => "Archives",
            Category::Installers => "Installers",
            Category::Code => "Code",
            Category::DiskImages => "Disk images",
            Category::Backups => "Backups",
            Category::Fonts => "Fonts",
            Category::Other => "Other",
        }
    }

    /// Stable identifier for the CSV export and the cached snapshot.
    pub fn slug(self) -> &'static str {
        match self {
            Category::Documents => "documents",
            Category::Images => "images",
            Category::Video => "video",
            Category::Audio => "audio",
            Category::Archives => "archives",
            Category::Installers => "installers",
            Category::Code => "code",
            Category::DiskImages => "disk-images",
            Category::Backups => "backups",
            Category::Fonts => "fonts",
            Category::Other => "other",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Category::Documents => 0,
            Category::Images => 1,
            Category::Video => 2,
            Category::Audio => 3,
            Category::Archives => 4,
            Category::Installers => 5,
            Category::Code => 6,
            Category::DiskImages => 7,
            Category::Backups => 8,
            Category::Fonts => 9,
            Category::Other => 10,
        }
    }

    pub fn from_index(index: usize) -> Category {
        Category::ALL[index.min(Category::ALL.len() - 1)]
    }

    /// The kind of a file by its name, using the text after the last dot.
    pub fn of_name(name: &str) -> Category {
        Category::of_bytes(name.as_bytes())
    }

    /// The kind of a path by its final component.
    pub fn of_path(path: &Path) -> Category {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            match path.file_name() {
                Some(name) => Category::of_bytes(name.as_bytes()),
                None => Category::Other,
            }
        }
        #[cfg(not(unix))]
        {
            match path.file_name().and_then(|name| name.to_str()) {
                Some(name) => Category::of_name(name),
                None => Category::Other,
            }
        }
    }

    /// The kind of a full file name. A leading dot (`.bashrc`) is a name, not
    /// an extension.
    pub fn of_bytes(name: &[u8]) -> Category {
        let Some(dot) = name.iter().rposition(|&byte| byte == b'.') else {
            return Category::Other;
        };
        if dot == 0 || dot + 1 >= name.len() || name.len() - dot - 1 > 16 {
            return Category::Other;
        }
        let mut ext = [0u8; 16];
        for (slot, &byte) in ext.iter_mut().zip(&name[dot + 1..]) {
            *slot = byte.to_ascii_lowercase();
        }
        Category::of_ascii(&ext[..name.len() - dot - 1])
    }

    /// The kind of a UTF-16 file name, for the Windows listing's wide buffer.
    pub fn of_wide(name: &[u16]) -> Category {
        let Some(dot) = name.iter().rposition(|&unit| unit == b'.' as u16) else {
            return Category::Other;
        };
        let ext = &name[dot + 1..];
        if dot == 0 || ext.is_empty() || ext.len() > 16 {
            return Category::Other;
        }
        let mut ascii = [0u8; 16];
        for (slot, &unit) in ascii.iter_mut().zip(ext) {
            if unit > 0x7f {
                return Category::Other;
            }
            *slot = (unit as u8).to_ascii_lowercase();
        }
        Category::of_ascii(&ascii[..ext.len()])
    }

    fn of_ascii(ext: &[u8]) -> Category {
        match ext {
            b"pdf" | b"doc" | b"docx" | b"xls" | b"xlsx" | b"ppt" | b"pptx" | b"txt" | b"rtf"
            | b"odt" | b"ods" | b"odp" | b"csv" | b"epub" | b"mobi" | b"azw3" | b"md"
            | b"pages" | b"numbers" | b"key" => Category::Documents,
            b"jpg" | b"jpeg" | b"jfif" | b"png" | b"gif" | b"bmp" | b"tif" | b"tiff"
            | b"webp" | b"heic" | b"heif" | b"avif" | b"svg" | b"ico" | b"raw" | b"cr2"
            | b"cr3" | b"nef" | b"arw" | b"dng" | b"orf" | b"rw2" | b"psd" | b"xcf" | b"ai"
            | b"eps" => Category::Images,
            // `.ts` is claimed by both TypeScript and MPEG transport streams.
            // The stream is the one big enough to move a total, so video wins.
            b"mp4" | b"m4v" | b"mkv" | b"avi" | b"mov" | b"wmv" | b"flv" | b"webm" | b"mpg"
            | b"mpeg" | b"m2ts" | b"mts" | b"ts" | b"3gp" | b"ogv" | b"vob" => Category::Video,
            b"mp3" | b"wav" | b"flac" | b"aac" | b"ogg" | b"oga" | b"m4a" | b"wma" | b"aiff"
            | b"aif" | b"opus" | b"mid" | b"midi" | b"amr" | b"ape" => Category::Audio,
            b"zip" | b"7z" | b"rar" | b"tar" | b"gz" | b"tgz" | b"bz2" | b"tbz2" | b"xz"
            | b"zst" | b"cab" | b"lzh" | b"arj" => Category::Archives,
            b"exe" | b"msi" | b"msix" | b"appx" | b"appxbundle" | b"dmg" | b"pkg" | b"deb"
            | b"rpm" | b"appimage" | b"apk" => Category::Installers,
            b"rs" | b"tsx" | b"js" | b"jsx" | b"mjs" | b"cjs" | b"py" | b"java"
            | b"c" | b"h" | b"cpp" | b"cc" | b"cxx" | b"hpp" | b"cs" | b"go" | b"rb"
            | b"php" | b"swift" | b"kt" | b"kts" | b"scala" | b"lua" | b"pl" | b"pm"
            | b"sh" | b"bash" | b"zsh" | b"bat" | b"cmd" | b"ps1" | b"html" | b"htm"
            | b"css" | b"scss" | b"sass" | b"less" | b"json" | b"toml" | b"yaml" | b"yml"
            | b"xml" | b"sql" | b"vue" | b"svelte" | b"dart" | b"ipynb" | b"gradle"
            | b"cmake" => Category::Code,
            b"iso" | b"img" | b"vhd" | b"vhdx" | b"vmdk" | b"vdi" | b"qcow" | b"qcow2"
            | b"wim" | b"vcd" => Category::DiskImages,
            b"bak" | b"backup" | b"bkp" | b"old" | b"orig" | b"tmp" | b"temp" | b"swp"
            | b"swo" | b"sav" | b"wbcat" | b"bkf" => Category::Backups,
            b"ttf" | b"otf" | b"woff" | b"woff2" | b"ttc" | b"fon" | b"pfb" | b"pfm" => {
                Category::Fonts
            }
            _ => Category::Other,
        }
    }
}

/// Bytes and files of one category.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bucket {
    pub bytes: u64,
    pub files: u64,
}

/// Per-category totals over every file the walk counted.
#[derive(Clone, Debug, Default)]
pub struct Buckets {
    counts: [Bucket; Category::ALL.len()],
}

impl Buckets {
    pub fn add(&mut self, category: Category, size: u64) {
        let slot = &mut self.counts[category.index()];
        slot.bytes = slot.bytes.saturating_add(size);
        slot.files = slot.files.saturating_add(1);
    }

    pub fn merge(&mut self, other: &Buckets) {
        for (slot, add) in self.counts.iter_mut().zip(&other.counts) {
            slot.bytes = slot.bytes.saturating_add(add.bytes);
            slot.files = slot.files.saturating_add(add.files);
        }
    }

    pub fn get(&self, category: Category) -> Bucket {
        self.counts[category.index()]
    }

    pub fn total(&self) -> Bucket {
        self.counts.iter().fold(Bucket::default(), |sum, slot| Bucket {
            bytes: sum.bytes.saturating_add(slot.bytes),
            files: sum.files.saturating_add(slot.files),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.counts.iter().all(|slot| slot.files == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Category, Bucket)> + '_ {
        Category::ALL
            .into_iter()
            .map(|category| (category, self.counts[category.index()]))
    }

    /// Mutable access to one category's totals, for the snapshot decoder.
    pub(crate) fn slot(&mut self, category: Category) -> &mut Bucket {
        &mut self.counts[category.index()]
    }
}

/// The characters an extension may be built from, in key order.
///
/// Six bits hold 64 values; the accepted set has 40 once ASCII is case-folded
/// (26 letters, 10 digits, `-`, `_`, `+`, `.`). That is what makes the packing
/// lossless — every accepted extension decodes back to exactly itself.
const EXT_ALPHABET: [u8; 40] = *b"abcdefghijklmnopqrstuvwxyz0123456789-_+.";

/// Most characters a key can carry. A longer extension is rare enough that
/// leaving it out of the breakdown beats keeping a truncated label.
const MAX_EXT_KEY: usize = 10;

/// The key of a file name's extension, or `None` when it has none worth
/// counting.
///
/// A key packs the extension into a `u64`: the low four bits hold the length,
/// the remaining sixty up to ten 6-bit characters, first character in the
/// highest group. The walker keeps its per-directory totals in a
/// `HashMap<u64, Bucket>`, so a directory with a million files allocates no
/// extension strings at all; the label is decoded once per extension for the
/// whole scan, when the key is first merged into the index.
pub fn ext_key_str(name: &str) -> Option<u64> {
    ext_key_bytes(name.as_bytes())
}

/// [`ext_key_str`] over the bytes of a file name, for a Unix directory entry.
pub fn ext_key_bytes(name: &[u8]) -> Option<u64> {
    // The extension is what follows the *last* dot of the whole name, so
    // `archive.tar.gz` counts as a `.gz`. A dot at index zero makes a dot-file
    // name (`.bashrc`), not an extension. Those are the same rules
    // `Category::of_bytes` uses, so the category totals and the extension
    // totals always describe the same files.
    let dot = name.iter().rposition(|&byte| byte == b'.')?;
    if dot == 0 {
        return None;
    }
    pack_ext(&name[dot + 1..])
}

/// [`ext_key_str`] over the UTF-16 name the Windows listing already holds, so
/// a file never needs its path rebuilt just to be counted by extension.
pub fn ext_key_wide(name: &[u16]) -> Option<u64> {
    let dot = name.iter().rposition(|&unit| unit == b'.' as u16)?;
    if dot == 0 {
        return None;
    }
    let ext = &name[dot + 1..];
    if ext.is_empty() || ext.len() > MAX_EXT_KEY {
        return None;
    }
    let mut narrow = [0u8; MAX_EXT_KEY];
    for (slot, &unit) in narrow.iter_mut().zip(ext) {
        // A non-ASCII extension is left out rather than folded to something
        // else: an invented label would be worse than a missing one.
        if unit > 0x7f {
            return None;
        }
        *slot = unit as u8;
    }
    pack_ext(&narrow[..ext.len()])
}

/// Pack an extension that already followed a dot in its file name.
///
/// The window is one to sixteen characters, the same one [`Category::of_bytes`]
/// uses, but a key can only carry ten, and an eleven-character extension is a
/// genus of its own; anything longer is left out rather than truncated under a
/// shared label.
fn pack_ext(ext: &[u8]) -> Option<u64> {
    if ext.is_empty() || ext.len() > MAX_EXT_KEY {
        return None;
    }
    let mut key: u64 = 0;
    for (index, &byte) in ext.iter().enumerate() {
        key |= (ext_char_value(byte)? as u64) << (58 - 6 * index);
    }
    // The length rides in the bits the last character group leaves free, so a
    // key says exactly how much of it is real.
    Some(key | ext.len() as u64)
}

/// The 6-bit value of one accepted extension character, case-folded.
fn ext_char_value(byte: u8) -> Option<u8> {
    let byte = byte.to_ascii_lowercase();
    Some(match byte {
        b'a'..=b'z' => byte - b'a',
        b'0'..=b'9' => 26 + (byte - b'0'),
        b'-' => 36,
        b'_' => 37,
        b'+' => 38,
        b'.' => 39,
        _ => return None,
    })
}

/// The extension a key stands for.
///
/// Only keys built by the packers reach this, so the length is a valid 1..=10
/// and every 6-bit group is in range; the clamps are belt and braces so that a
/// bad key could never panic a walk.
fn decode_ext_key(key: u64) -> String {
    let length = ((key & 0x0f) as usize).min(MAX_EXT_KEY);
    let mut ext = String::with_capacity(length);
    for index in 0..length {
        let value = ((key >> (58 - 6 * index)) & 0x3f) as usize;
        ext.push(EXT_ALPHABET[value.min(EXT_ALPHABET.len() - 1)] as char);
    }
    ext
}

/// How many recent years the age histogram keeps one slot for.
pub const AGE_YEARS: usize = 30;
/// Slot for files modified before the oldest kept year.
pub const AGE_OLDER: usize = AGE_YEARS;
/// Slot for files whose modification date the walk could not read.
pub const AGE_UNKNOWN: usize = AGE_YEARS + 1;
/// Number of slots in an age histogram.
pub const AGE_SLOTS: usize = AGE_YEARS + 2;

/// When the files of a scan were last written, as bytes and file counts per
/// calendar year.
///
/// Slot `i` below [`AGE_YEARS`] is the year `base_year - i`; the last two
/// slots collect everything older than the window and everything the walk
/// could not date. Storing years rather than "days ago" keeps a snapshot
/// truthful after it has sat on disk for a while, and the window is small
/// enough to write into every snapshot without noticing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ages {
    slots: [Bucket; AGE_SLOTS],
    base_year: i32,
}

impl Default for Ages {
    fn default() -> Self {
        Ages::new(current_year())
    }
}

impl Ages {
    pub fn new(base_year: i32) -> Self {
        Ages {
            slots: [Bucket::default(); AGE_SLOTS],
            base_year,
        }
    }

    /// The calendar year whose files fill slot zero.
    pub fn base_year(&self) -> i32 {
        self.base_year
    }

    /// Bytes and files in one slot; out-of-range indices clamp to the last.
    pub fn slot(&self, index: usize) -> Bucket {
        self.slots[index.min(AGE_SLOTS - 1)]
    }

    /// The calendar year a slot stands for, when it stands for a single year.
    pub fn slot_year(&self, index: usize) -> Option<i32> {
        (index < AGE_YEARS).then(|| self.base_year - index as i32)
    }

    /// Count one file. `modified` is seconds since the Unix epoch, or `-1`
    /// when the walk could not read it.
    pub fn add(&mut self, modified: i64, size: u64) {
        let index = self.index_for(modified);
        let slot = &mut self.slots[index];
        slot.bytes = slot.bytes.saturating_add(size);
        slot.files = slot.files.saturating_add(1);
    }

    /// Merge another histogram. Two walks of the same tree share a base year;
    /// aligning by calendar year keeps a merge correct even if one does not.
    pub fn merge(&mut self, other: &Ages) {
        for (index, slot) in other.slots.iter().enumerate() {
            let target = match other.slot_year(index) {
                Some(year) => self.index_for_year(year),
                None => index,
            };
            let into = &mut self.slots[target];
            into.bytes = into.bytes.saturating_add(slot.bytes);
            into.files = into.files.saturating_add(slot.files);
        }
    }

    pub fn total(&self) -> Bucket {
        self.slots.iter().fold(Bucket::default(), |sum, slot| Bucket {
            bytes: sum.bytes.saturating_add(slot.bytes),
            files: sum.files.saturating_add(slot.files),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(|slot| slot.files == 0)
    }

    /// Refill one slot, for the snapshot decoder.
    pub(crate) fn set_slot(&mut self, index: usize, bucket: Bucket) {
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = bucket;
        }
    }

    fn index_for(&self, modified: i64) -> usize {
        if modified < 0 {
            return AGE_UNKNOWN;
        }
        self.index_for_year(year_of(modified))
    }

    fn index_for_year(&self, year: i32) -> usize {
        let back = self.base_year - year;
        if back < 0 {
            0
        } else if back as usize >= AGE_YEARS {
            AGE_OLDER
        } else {
            back as usize
        }
    }
}

/// Calendar year of a Unix timestamp, in UTC.
fn year_of(seconds: i64) -> i32 {
    // Days since the epoch to a proleptic Gregorian year, without pulling in a
    // date crate for the one arithmetic an age bucket needs.
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (year + (month <= 2) as i64) as i32
}

fn current_year() -> i32 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0);
    year_of(seconds)
}

/// Size classes of the file-size distribution.
///
/// The classes are wide enough that a volume's shape reads at a glance: a
/// million tiny files fill the first bars, a video library fills the last.
pub const SIZE_SLOTS: usize = 8;

pub const SIZE_LABELS: [&str; SIZE_SLOTS] = [
    "Under 1 KB",
    "1–10 KB",
    "10–100 KB",
    "100 KB–1 MB",
    "1–10 MB",
    "10–100 MB",
    "100 MB–1 GB",
    "1 GB and up",
];

/// Bytes and files per size class.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SizeHist {
    slots: [Bucket; SIZE_SLOTS],
}

impl SizeHist {
    /// Count one file. The walker calls this for every file it keeps, so the
    /// distribution covers the same files as the category and age totals.
    pub fn add(&mut self, size: u64) {
        let slot = &mut self.slots[size_slot(size)];
        slot.bytes = slot.bytes.saturating_add(size);
        slot.files = slot.files.saturating_add(1);
    }

    pub fn merge(&mut self, other: &SizeHist) {
        for (slot, add) in self.slots.iter_mut().zip(&other.slots) {
            slot.bytes = slot.bytes.saturating_add(add.bytes);
            slot.files = slot.files.saturating_add(add.files);
        }
    }

    /// Bytes and files in one class; out-of-range indices clamp to the last.
    pub fn slot(&self, index: usize) -> Bucket {
        self.slots[index.min(SIZE_SLOTS - 1)]
    }

    pub fn total(&self) -> Bucket {
        self.slots.iter().fold(Bucket::default(), |sum, slot| Bucket {
            bytes: sum.bytes.saturating_add(slot.bytes),
            files: sum.files.saturating_add(slot.files),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(|slot| slot.files == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, Bucket)> + '_ {
        (0..SIZE_SLOTS).map(|index| (index, self.slots[index]))
    }

    /// Refill one slot, for the snapshot decoder.
    pub(crate) fn set_slot(&mut self, index: usize, bucket: Bucket) {
        if let Some(slot) = self.slots.get_mut(index) {
            *slot = bucket;
        }
    }
}

fn size_slot(size: u64) -> usize {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if size < KB {
        0
    } else if size < 10 * KB {
        1
    } else if size < 100 * KB {
        2
    } else if size < MB {
        3
    } else if size < 10 * MB {
        4
    } else if size < 100 * MB {
        5
    } else if size < GB {
        6
    } else {
        7
    }
}

/// One file the index kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    /// Display path, the same shape the tree uses (`\\?\` stripped).
    pub path: String,
    pub size: u64,
    /// Seconds since the Unix epoch, `-1` when the walk could not tell.
    pub modified: i64,
}

/// Totals for one file extension, for the type breakdown.
///
/// `ext` is lower-case and carries no leading dot, which is the shape the
/// views print, so they can render it without touching it first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtHit {
    pub ext: String,
    pub bytes: u64,
    pub files: u64,
}

/// One folder the walker ranked.
///
/// `files` and `dirs` are the folder's own recursive counts, the same numbers
/// the tree shows, so a row can say "12 000 files in 340 folders" without
/// being expanded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirHit {
    pub path: String,
    pub size: u64,
    pub files: u64,
    pub dirs: u64,
}

/// What a finished walk knows about files outside the tree.
#[derive(Clone, Debug, Default)]
pub struct ScanIndex {
    /// Biggest files first, at most [`TOP_FILES`].
    pub files: Vec<FileHit>,
    /// Large files first, at most [`BIG_FILES`]; duplicate candidates.
    pub big: Vec<FileHit>,
    pub buckets: Buckets,
    /// Last-write dates of every counted file, by year.
    pub ages: Ages,
    /// Biggest folders anywhere under the root, scan root excluded, at most
    /// [`TOP_DIRS`](crate::scanner::TOP_DIRS).
    ///
    /// A folder's size is not final until its whole subtree has been read, and
    /// a worker cannot know when that is, so these are whole-tree facts filled
    /// in by [`summarize`](crate::scanner::summarize) after the walk rather
    /// than accumulated by the workers. Empty until then.
    pub dirs: Vec<DirHit>,
    /// Readable folders with nothing in them at all, by path, at most
    /// [`EMPTY_DIRS`](crate::scanner::EMPTY_DIRS).
    pub empty: Vec<DirHit>,
    /// Extension totals over every counted file, biggest first, at most
    /// [`TOP_EXTS`].
    pub exts: Vec<ExtHit>,
    /// The scan's files grouped by size class.
    pub sizes: SizeHist,
}

impl ScanIndex {
    /// Bytes and files across every category.
    pub fn total(&self) -> Bucket {
        self.buckets.total()
    }
}

/// Running totals for one extension while the walk is in progress.
///
/// The label is decoded from its packed key only when the extension is first
/// seen anywhere in the walk: a directory listing carries nothing but keys and
/// numbers, so a volume with a million `.jpg` files allocates one `"jpg"`.
struct ExtTotals {
    ext: String,
    bytes: u64,
    files: u64,
}

/// Collects [`ScanIndex`] while the walker runs.
pub struct FileIndex {
    top: Mutex<Vec<FileHit>>,
    top_floor: AtomicU64,
    top_cap: usize,
    big: Mutex<Vec<FileHit>>,
    big_floor: AtomicU64,
    big_cap: usize,
    buckets: Mutex<Buckets>,
    ages: Mutex<Ages>,
    sizes: Mutex<SizeHist>,
    /// Extension totals keyed by [`ext_key_bytes`]. A shared map rather than a
    /// per-directory one, so the label is allocated once per extension for the
    /// whole volume instead of once per directory.
    exts: Mutex<HashMap<u64, ExtTotals>>,
    /// The calendar year the age histogram's slot zero stands for. Fixed when
    /// the walk starts, so every worker files its dates against the same year.
    ages_base: i32,
}

impl Default for FileIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl FileIndex {
    pub fn new() -> Self {
        FileIndex::with_caps(TOP_FILES, BIG_FILES)
    }

    fn with_caps(top_cap: usize, big_cap: usize) -> Self {
        let ages_base = current_year();
        FileIndex {
            top: Mutex::new(Vec::new()),
            top_floor: AtomicU64::new(0),
            top_cap,
            big: Mutex::new(Vec::new()),
            // A file needs to be at least `BIG_FLOOR` bytes to be listed.
            big_floor: AtomicU64::new(BIG_FLOOR - 1),
            big_cap,
            buckets: Mutex::new(Buckets::default()),
            sizes: Mutex::new(SizeHist::default()),
            ages: Mutex::new(Ages::new(ages_base)),
            exts: Mutex::new(HashMap::new()),
            ages_base,
        }
    }

    /// The calendar year whose files fill age slot zero for this walk.
    pub fn ages_base(&self) -> i32 {
        self.ages_base
    }

    /// Merge one directory's age histogram.
    pub fn add_ages(&self, ages: &Ages) {
        match self.ages.lock() {
            Ok(mut guard) => guard.merge(ages),
            Err(poisoned) => poisoned.into_inner().merge(ages),
        }
    }

    /// Merge one directory's size distribution.
    pub fn add_sizes(&self, sizes: &SizeHist) {
        match self.sizes.lock() {
            Ok(mut guard) => guard.merge(sizes),
            Err(poisoned) => poisoned.into_inner().merge(sizes),
        }
    }

    /// Whether [`FileIndex::offer`] would keep this size. Lets a caller decide
    /// whether building a path for it is worth the allocation.
    pub fn wants(&self, size: u64) -> bool {
        size > self.top_floor.load(Ordering::Relaxed)
            || (size >= BIG_FLOOR && size > self.big_floor.load(Ordering::Relaxed))
    }

    /// Offer one walked file. Cheap when the file is below both floors.
    pub fn offer(&self, path: &Path, size: u64, modified: i64) {
        if size == 0 {
            return;
        }
        let keep_top = size > self.top_floor.load(Ordering::Relaxed);
        let keep_big = size >= BIG_FLOOR && size > self.big_floor.load(Ordering::Relaxed);
        if !keep_top && !keep_big {
            return;
        }
        let text = display_path(path);
        if keep_top {
            Self::push(&self.top, &self.top_floor, self.top_cap, FileHit {
                path: text.clone(),
                size,
                modified,
            });
        }
        if keep_big {
            Self::push(&self.big, &self.big_floor, self.big_cap, FileHit {
                path: text,
                size,
                modified,
            });
        }
    }

    fn push(list: &Mutex<Vec<FileHit>>, floor: &AtomicU64, cap: usize, hit: FileHit) {
        let mut guard = match list.lock() {
            Ok(guard) => guard,
            // A poisoned lock means a worker panicked; the list is still usable
            // as a bag of candidates, so keep going rather than dropping it.
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.push(hit);
        // Trim only once the buffer is twice the cap: sorting on every push
        // would turn the hot path into a comparison storm.
        if guard.len() > cap.max(1) * 2 {
            guard.sort_unstable_by(|left, right| right.size.cmp(&left.size));
            guard.truncate(cap.max(1));
            if let Some(last) = guard.last() {
                floor.store(last.size, Ordering::Relaxed);
            }
        }
    }

    /// Merge the totals of one directory listing.
    pub fn add_buckets(&self, buckets: &Buckets) {
        match self.buckets.lock() {
            Ok(mut guard) => guard.merge(buckets),
            Err(poisoned) => poisoned.into_inner().merge(buckets),
        }
    }

    /// Merge one directory's per-extension totals.
    ///
    /// The per-directory map holds packed keys and numbers only, so the label
    /// string is built here — and `or_insert_with` means only when this
    /// extension has not been seen anywhere else in the walk yet.
    pub fn add_exts(&self, exts: &HashMap<u64, Bucket>) {
        if exts.is_empty() {
            return;
        }
        let mut guard = match self.exts.lock() {
            Ok(guard) => guard,
            // A poisoned lock means a worker panicked; the totals gathered so
            // far are still usable, so keep counting rather than dropping them.
            Err(poisoned) => poisoned.into_inner(),
        };
        for (&key, bucket) in exts {
            let totals = guard.entry(key).or_insert_with(|| ExtTotals {
                ext: decode_ext_key(key),
                bytes: 0,
                files: 0,
            });
            totals.bytes = totals.bytes.saturating_add(bucket.bytes);
            totals.files = totals.files.saturating_add(bucket.files);
        }
    }

    /// The finished index, biggest files first.
    pub fn finish(self) -> ScanIndex {
        let mut files = self
            .top
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        files.sort_unstable_by(|left, right| {
            right
                .size
                .cmp(&left.size)
                .then_with(|| left.path.cmp(&right.path))
        });
        files.truncate(self.top_cap.max(1));

        let mut big = self
            .big
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        big.sort_unstable_by(|left, right| {
            right
                .size
                .cmp(&left.size)
                .then_with(|| left.path.cmp(&right.path))
        });
        big.truncate(self.big_cap.max(1));

        let buckets = self
            .buckets
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let ages = self
            .ages
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let sizes = self
            .sizes
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let mut exts: Vec<ExtHit> = self
            .exts
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .into_iter()
            .map(|(_, totals)| ExtHit {
                ext: totals.ext,
                bytes: totals.bytes,
                files: totals.files,
            })
            .collect();
        // The label breaks a byte tie rather than the hash-map order, so two
        // scans of the same volume list the same extensions in the same order.
        exts.sort_unstable_by(|left, right| {
            right
                .bytes
                .cmp(&left.bytes)
                .then_with(|| left.ext.cmp(&right.ext))
        });
        exts.truncate(TOP_EXTS.max(1));

        ScanIndex {
            files,
            big,
            buckets,
            ages,
            // The folder lists are whole-tree facts the walk cannot accumulate;
            // `scanner::summarize` fills them in once the tree is finished.
            dirs: Vec::new(),
            empty: Vec::new(),
            exts,
            sizes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_extensions() {
        let cases = [
            ("movie.mp4", Category::Video),
            ("photo.JPEG", Category::Images),
            ("song.flac", Category::Audio),
            ("report.pdf", Category::Documents),
            ("backup.zip", Category::Archives),
            ("setup.msi", Category::Installers),
            ("main.rs", Category::Code),
            ("debian.iso", Category::DiskImages),
            (".bashrc", Category::Other),
            ("notes", Category::Other),
            ("archive.unknownext", Category::Other),
        ];
        for (name, expected) in cases {
            assert_eq!(Category::of_name(name), expected, "{name}");
        }
    }

    #[test]
    fn every_category_has_a_distinct_slot() {
        let mut seen = [false; Category::ALL.len()];
        for category in Category::ALL {
            assert!(!seen[category.index()], "{category:?} shares a slot");
            seen[category.index()] = true;
            assert_eq!(Category::from_index(category.index()), category);
            assert!(!category.label().is_empty());
            assert!(!category.slug().is_empty());
        }
    }

    #[test]
    fn buckets_sum_and_merge() {
        let mut left = Buckets::default();
        left.add(Category::Video, 100);
        left.add(Category::Video, 50);
        left.add(Category::Images, 25);
        let mut right = Buckets::default();
        right.add(Category::Video, 5);
        left.merge(&right);

        assert_eq!(left.get(Category::Video), Bucket { bytes: 155, files: 3 });
        assert_eq!(left.get(Category::Images), Bucket { bytes: 25, files: 1 });
        assert_eq!(left.total(), Bucket { bytes: 180, files: 4 });
        assert!(!left.is_empty());
        assert_eq!(left.iter().count(), Category::ALL.len());
    }

    #[test]
    fn keeps_only_the_biggest_files() {
        let index = FileIndex::with_caps(3, 3);
        for size in (1..=10).rev() {
            index.offer(Path::new("C:\\x\\file.bin"), size, 0);
        }
        // The list trims itself when it overflows, so the first six offers are
        // enough to raise the floor above the small ones.
        let scan = index.finish();
        assert!(scan.files.len() <= 3);
        let sizes: Vec<u64> = scan.files.iter().map(|hit| hit.size).collect();
        assert_eq!(sizes, vec![10, 9, 8]);
    }

    #[test]
    fn a_floor_rises_as_the_list_fills() {
        let index = FileIndex::with_caps(2, 2);
        for size in [1_000_000u64, 2, 3, 4, 5, 6] {
            index.offer(Path::new("C:\\x\\file.bin"), size, 0);
        }
        // After the buffer trims, only files bigger than the kept ones are
        // accepted, so a tiny file offered later is dropped without a path.
        assert!(!index.wants(1));
        assert!(index.wants(1_000_001));
    }

    #[test]
    fn big_files_need_a_megabyte() {
        let index = FileIndex::with_caps(100, 100);
        index.offer(Path::new("C:\\x\\small.bin"), BIG_FLOOR - 1, 0);
        index.offer(Path::new("C:\\x\\large.bin"), BIG_FLOOR, 0);
        let scan = index.finish();
        assert_eq!(scan.files.len(), 2, "both belong in the largest-file list");
        assert_eq!(scan.big.len(), 1, "only the big one is a duplicate candidate");
        assert!(scan.big[0].path.ends_with("large.bin"));
    }

    #[test]
    fn size_classes_follow_the_order_of_magnitude() {
        let mut sizes = SizeHist::default();
        for size in [0, 1, 1023, 1024, 10 * 1024 - 1, 10 * 1024, 1024 * 1024,
                     1024 * 1024 * 1024] {
            sizes.add(size);
        }
        assert_eq!(sizes.slot(0), Bucket { bytes: 1024, files: 3 });
        assert_eq!(sizes.slot(1), Bucket { bytes: 1024 + 10 * 1024 - 1, files: 2 });
        assert_eq!(sizes.slot(2), Bucket { bytes: 10 * 1024, files: 1 });
        assert_eq!(sizes.slot(4), Bucket { bytes: 1024 * 1024, files: 1 });
        assert_eq!(sizes.slot(7), Bucket { bytes: 1024 * 1024 * 1024, files: 1 });
        assert_eq!(sizes.total(), Bucket {
            bytes: 1024 + 1024 + 10 * 1024 - 1 + 10 * 1024 + 1024 * 1024
                + 1024 * 1024 * 1024,
            files: 8,
        });
    }

    #[test]
    fn size_classes_merge_across_directories() {
        let mut left = SizeHist::default();
        left.add(500);
        left.add(5000);
        let mut right = SizeHist::default();
        right.add(500);
        left.merge(&right);
        assert_eq!(left.slot(0), Bucket { bytes: 1000, files: 2 });
        assert_eq!(left.slot(1), Bucket { bytes: 5000, files: 1 });
    }

    #[test]
    fn every_size_class_has_a_label() {
        assert_eq!(SIZE_LABELS.len(), SIZE_SLOTS);
        assert!(SIZE_LABELS.iter().all(|label| !label.is_empty()));
    }

    #[test]
    fn age_slots_count_calendar_years() {
        let mut ages = Ages::new(2026);
        ages.add(1_767_225_600, 30); // 2026-01-15
        ages.add(1_798_675_200, 40); // 2026-12-31, still slot zero
        ages.add(1_748_736_000, 50); // 2025-06-01
        ages.add(1_709_164_800, 60); // 2024-02-29
        ages.add(833_587_200, 70); // 1996-06-01, before the window
        ages.add(0, 80); // 1970, before the window
        ages.add(-1, 90); // the walk could not date it

        assert_eq!(ages.slot(0), Bucket { bytes: 70, files: 2 });
        assert_eq!(ages.slot(1), Bucket { bytes: 50, files: 1 });
        assert_eq!(ages.slot(2), Bucket { bytes: 60, files: 1 });
        assert_eq!(ages.slot(AGE_OLDER), Bucket { bytes: 150, files: 2 });
        assert_eq!(ages.slot(AGE_UNKNOWN), Bucket { bytes: 90, files: 1 });
        assert_eq!(ages.slot_year(0), Some(2026));
        assert_eq!(ages.slot_year(AGE_YEARS - 1), Some(1997));
        assert_eq!(ages.slot_year(AGE_OLDER), None);
        assert_eq!(ages.total(), Bucket { bytes: 420, files: 7 });
    }

    #[test]
    fn age_histograms_merge_by_calendar_year() {
        let mut early = Ages::new(2026);
        early.add(1_748_736_000, 100); // 2025
        let mut late = Ages::new(2027);
        late.add(1_748_736_000, 50); // 2025, slot two there
        late.add(1_767_225_600, 25); // 2026

        late.merge(&early);
        assert_eq!(late.slot(2), Bucket { bytes: 150, files: 2 });
        assert_eq!(late.slot(1), Bucket { bytes: 25, files: 1 });
    }

    #[test]
    fn the_walk_s_ages_ride_along_with_the_index() {
        let index = FileIndex::with_caps(4, 4);
        let mut ages = Ages::new(2026);
        ages.add(1_748_736_000, 10);
        index.add_ages(&ages);
        let scan = index.finish();
        assert_eq!(scan.ages.slot(1), Bucket { bytes: 10, files: 1 });
    }

    #[test]
    fn buckets_only_count_offered_directories() {
        let index = FileIndex::new();
        let mut buckets = Buckets::default();
        buckets.add(Category::Documents, 10);
        index.add_buckets(&buckets);
        index.add_buckets(&Buckets::default());
        assert_eq!(index.finish().total(), Bucket { bytes: 10, files: 1 });
    }

    #[test]
    fn extension_keys_round_trip_and_fold_case() {
        let key = ext_key_str("photo.JPEG").expect("a plain extension");
        // Two names with the same extension in different cases share a key,
        // which is what makes the totals add up per extension rather than per
        // spelling.
        assert_eq!(Some(key), ext_key_str("holiday.jpeg"));
        assert_eq!(decode_ext_key(key), "jpeg");
        // Only the last dot matters: a doubled extension is the outer one.
        let gz = ext_key_str("archive.tar.gz").expect("a dotted name");
        assert_eq!(decode_ext_key(gz), "gz");
        // The punctuation in the accepted set survives the packing.
        let odd = ext_key_str("file.foo-bar_b+").expect("accepted characters");
        assert_eq!(decode_ext_key(odd), "foo-bar_b+");
        // Distinct keys stay distinct; otherwise two extensions would share a
        // label and the totals would quietly merge.
        assert_ne!(ext_key_str("file.ab"), ext_key_str("file.ba"));
    }

    #[test]
    fn extension_keys_reject_names_without_a_usable_extension() {
        for name in [
            // A dot-file's leading dot is a name, not an extension.
            ".bashrc",
            // No dot at all.
            "notes",
            // Over ten characters, and over sixteen: not worth a lossy label.
            "archive.unknown-extension-name",
            "file.abcdefghijk",
            // A trailing dot has nothing after it.
            "file.",
            // Characters outside letters, digits, `-`, `_`, `+`, `.`.
            "file.a b",
            "file.caf\u{e9}",
        ] {
            assert_eq!(ext_key_str(name), None, "{name}");
        }
        // Ten characters still fit, so the limit is exclusivity, not a stray
        // off-by-one that would drop common names.
        assert!(ext_key_str("file.abcdefghij").is_some());
    }

    #[test]
    fn every_accepted_extension_character_round_trips() {
        // The packing is only exact if every character has its own 6-bit
        // value; a missed mapping would silently merge two extensions into one
        // set of totals.
        for &byte in &EXT_ALPHABET {
            let text = (byte as char).to_string();
            let key = pack_ext(&[byte]).expect("every accepted character is keyable");
            assert_eq!(decode_ext_key(key), text);
        }
        // Ten characters fill the key exactly; eleven would have nowhere to go.
        let longest = "abcdefghij";
        assert_eq!(
            decode_ext_key(pack_ext(longest.as_bytes()).expect("ten fit")),
            longest
        );
        // Two different strings must never land on one key.
        assert_ne!(pack_ext(b"ab"), pack_ext(b"ba"));
        assert_ne!(pack_ext(b"a"), pack_ext(b"aa"));
    }

    #[test]
    fn wide_and_narrow_names_share_a_key() {
        let wide: Vec<u16> = "photo.JPEG".encode_utf16().collect();
        assert_eq!(ext_key_wide(&wide), ext_key_bytes(b"photo.JPEG"));
        // A UTF-16 name with a character outside ASCII has no key at all.
        let wide: Vec<u16> = "photo.JPG\u{00e9}".encode_utf16().collect();
        assert_eq!(ext_key_wide(&wide), None);
    }

    #[test]
    fn extension_totals_merge_across_directories() {
        let index = FileIndex::new();
        let mut first = HashMap::new();
        first.insert(ext_key_str("photo.JPG").unwrap(), Bucket { bytes: 100, files: 1 });
        first.insert(ext_key_str("notes.txt").unwrap(), Bucket { bytes: 10, files: 1 });
        first.insert(ext_key_str("empty.dat").unwrap(), Bucket { bytes: 0, files: 1 });
        let mut second = HashMap::new();
        second.insert(ext_key_str("other.jpg").unwrap(), Bucket { bytes: 50, files: 2 });
        second.insert(ext_key_str("another.aaa").unwrap(), Bucket::default());
        index.add_exts(&first);
        index.add_exts(&second);
        index.add_exts(&HashMap::new());

        let scan = index.finish();
        assert_eq!(
            scan.exts,
            vec![
                ExtHit { ext: "jpg".into(), bytes: 150, files: 3 },
                ExtHit { ext: "txt".into(), bytes: 10, files: 1 },
                // A byte tie is broken by the label, so the order is stable
                // across runs (a hash map has none of its own).
                ExtHit { ext: "aaa".into(), bytes: 0, files: 0 },
                ExtHit { ext: "dat".into(), bytes: 0, files: 1 },
            ],
            "totals add up, labels are lower-case and have no dot"
        );
    }
}
