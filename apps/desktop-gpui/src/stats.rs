//! Scan-activity statistics for the Stats view.
//!
//! Every finished scan leaves one measurement in the root's history file. This
//! module folds those measurements into the numbers the page shows: the day
//! calendar, the busiest hour, the weekday split, and the streak. It also
//! folds the current scan's index into the shares beside them, so the view can
//! answer "how do I scan this volume" and "what does this volume hold" on one
//! page.
//!
//! The module is pure: it reads the history, the tree and the index, and never
//! touches the file system or the window.

use std::collections::BTreeMap;
use std::time::SystemTime;

use disk_scan::{Category, HistoryPoint, ScanIndex};

use crate::model::Node;
use crate::sys;
use crate::theme;

/// How many week columns the activity calendar draws.
pub const WEEKS: usize = 53;

/// Which unit the time-of-day chart plots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Scans,
    Bytes,
    Files,
}

impl Metric {
    pub fn label(self) -> &'static str {
        match self {
            Metric::Scans => "Scans",
            Metric::Bytes => "Bytes",
            Metric::Files => "Files",
        }
    }
}

/// One day of scan activity, in local time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Day {
    /// Days since the Unix epoch in the machine's time zone.
    pub ordinal: i64,
    pub scans: u64,
    pub bytes: u64,
    pub files: u64,
}

/// A cell of the activity calendar. `None` in [`Stats::weeks`] is a day after
/// today, which the grid leaves blank.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub day: Day,
    /// 0 for no scans, then 1..=4 in doubling buckets.
    pub level: u8,
    /// False for days before this volume's first saved scan: those were never
    /// watched, so they are drawn differently from a watched day with no scan.
    pub measured: bool,
    pub today: bool,
}

/// One segment of the total bar, or one row of a ranking card.
#[derive(Clone, Debug)]
pub struct Share {
    pub label: String,
    pub bytes: u64,
    /// Bytes over the total the share is measured against, in 0.0..=1.0.
    pub fraction: f64,
    /// The kind a colour can be picked for; `None` for a remainder row.
    pub category: Option<Category>,
}

/// Where a month starts in the calendar, for the labels above the grid.
#[derive(Clone, Copy, Debug)]
pub struct MonthMark {
    pub column: usize,
    pub label: &'static str,
}

/// Everything the Stats page draws.
pub struct Stats {
    pub scans: u64,
    /// Local day of the first saved scan.
    pub first_day: Option<i64>,
    /// Days from that first scan to today, inclusive.
    pub span_days: u32,
    pub average_bytes: u64,
    pub today: Day,
    pub week: Day,
    pub previous_week: Day,
    pub streak: u32,
    /// First day of the streak still running, when there is one.
    pub streak_start: Option<i64>,
    pub longest_streak: u32,
    pub longest_start: Option<i64>,
    pub longest_end: Option<i64>,
    pub busiest: Option<Day>,
    /// Days in the calendar window that hold at least one scan.
    pub active_days: u32,
    /// Days in the calendar window this volume has actually been watched, so
    /// a short history cannot be read as mostly idle days.
    pub measured_days: u32,
    /// Column-major calendar: one week per column, Sunday first.
    pub weeks: Vec<Vec<Option<Cell>>>,
    pub months: Vec<MonthMark>,
    pub hours: [u64; 24],
    pub peak_hour: Option<usize>,
    /// Night, morning, afternoon and evening totals, in that order.
    pub bands: [u64; 4],
    pub weekdays: [u64; 7],
    pub peak_weekday: Option<usize>,
    /// File kinds, biggest share first, with the small ones folded together.
    pub kinds: Vec<Share>,
    /// The scan root's own folders, biggest first.
    pub folders: Vec<Share>,
    /// Extensions, biggest first.
    pub exts: Vec<Share>,
    pub total_bytes: u64,
    pub total_files: u64,
    pub total_dirs: u64,
    /// Mean size of one counted file; 0 when the scan counted none.
    pub average_file_size: u64,
    /// Readable folders holding nothing at all.
    pub empty_folders: u32,
    /// The newest saved scan's day and size, for the performance card.
    pub last_day: Option<i64>,
    pub last_bytes: u64,
    /// Every byte the saved scans have walked, added together.
    pub data_walked: u64,
    pub largest_scan: Option<u64>,
    /// The most recent scan that recorded how long it took.
    pub last_timed: Option<TimedScan>,
    pub average_elapsed: Option<f64>,
    pub timed_scans: u32,
}

/// Fold the history and the finished scan into the page's numbers.
pub fn build(
    history: &[HistoryPoint],
    tree: &Node,
    index: &ScanIndex,
    now: SystemTime,
    metric: Metric,
) -> Stats {
    let mut measured: Vec<Measured> = Vec::with_capacity(history.len());
    let mut days: BTreeMap<i64, Day> = BTreeMap::new();
    let mut scanned_bytes = 0u64;

    for point in history {
        let Some(local) = sys::local_parts(point.at) else {
            continue;
        };
        let day = days_from_civil(local.year, local.month, local.day);
        measured.push(Measured {
            day,
            hour: local.hour.min(23) as usize,
            bytes: point.bytes,
            files: point.files,
            elapsed: point.elapsed.max(0.0),
        });
        let slot = days.entry(day).or_insert(Day {
            ordinal: day,
            ..Default::default()
        });
        slot.scans = slot.scans.saturating_add(1);
        slot.bytes = slot.bytes.saturating_add(point.bytes);
        slot.files = slot.files.saturating_add(point.files);
        scanned_bytes = scanned_bytes.saturating_add(point.bytes);
    }

    let today_ordinal = sys::local_parts(now)
        .map(|local| days_from_civil(local.year, local.month, local.day))
        .unwrap_or(0);
    let today_weekday = weekday_of(today_ordinal) as i64;
    let activity = activity(&days, today_ordinal);
    let first_day = days.keys().next().copied();

    let start = today_ordinal - (52 * 7 + today_weekday);
    // The denominator counts watched days only: a volume scanned for a week
    // must not read as "3 of 371 days active".
    let watched_from = first_day.map_or(today_ordinal + 1, |first| first.max(start));
    let measured_days = (today_ordinal - watched_from + 1)
        .clamp(0, (WEEKS * 7) as i64) as u32;

    let mut weeks = Vec::with_capacity(WEEKS);
    for column in 0..WEEKS {
        let mut week = Vec::with_capacity(7);
        for row in 0..7 {
            let ordinal = start + (column * 7 + row) as i64;
            if ordinal > today_ordinal {
                week.push(None);
                continue;
            }
            let day = days.get(&ordinal).copied().unwrap_or(Day {
                ordinal,
                ..Default::default()
            });
            week.push(Some(Cell {
                day,
                level: level(day.scans),
                measured: first_day.is_some_and(|first| ordinal >= first),
                today: ordinal == today_ordinal,
            }));
        }
        weeks.push(week);
    }

    let mut months = Vec::new();
    let mut previous_month = 0u32;
    for column in 0..WEEKS {
        let (_, month, _) = civil_from_days(start + column as i64 * 7);
        if column == 0 || month != previous_month {
            months.push(MonthMark {
                column,
                label: month_abbr(month),
            });
        }
        previous_month = month;
    }

    let mut hours = [0u64; 24];
    let mut weekdays = [0u64; 7];
    for point in &measured {
        let value = match metric {
            Metric::Scans => 1,
            Metric::Bytes => point.bytes,
            Metric::Files => point.files,
        };
        hours[point.hour] = hours[point.hour].saturating_add(value);
        let weekday = weekday_of(point.day);
        weekdays[weekday] = weekdays[weekday].saturating_add(value);
    }
    let bands = [
        hours[0..6].iter().sum(),
        hours[6..12].iter().sum(),
        hours[12..18].iter().sum(),
        hours[18..24].iter().sum(),
    ];

    let total_index = index.total().bytes.max(1);
    let kind_rows: Vec<(String, u64, Option<Category>)> = index
        .buckets
        .iter()
        .filter(|(_, bucket)| bucket.bytes > 0)
        .map(|(category, bucket)| (category.label().to_string(), bucket.bytes, Some(category)))
        .collect();
    let kinds = shares(kind_rows, total_index, 4, "Everything else");

    let folder_rows: Vec<(String, u64, Option<Category>)> = tree
        .children
        .iter()
        .filter(|child| child.is_dir() && child.size > 0)
        .map(|child| (child.name.clone(), child.size, None))
        .collect();
    let folders = shares(folder_rows, tree.size.max(1), 6, "Other");

    let ext_rows: Vec<(String, u64, Option<Category>)> = index
        .exts
        .iter()
        .filter(|hit| hit.bytes > 0)
        .map(|hit| {
            let category = Category::of_name(&format!("x.{}", hit.ext));
            (format!(".{}", hit.ext), hit.bytes, Some(category))
        })
        .collect();
    let exts = shares(ext_rows, total_index, 7, "Other");

    let timed: Vec<&Measured> = measured
        .iter()
        .filter(|point| point.elapsed > 0.0)
        .collect();
    let average_elapsed = if timed.is_empty() {
        None
    } else {
        Some(timed.iter().map(|point| point.elapsed).sum::<f64>() / timed.len() as f64)
    };
    let last_timed = timed.last().map(|point| TimedScan {
        day: point.day,
        bytes: point.bytes,
        files: point.files,
        elapsed: point.elapsed,
    });

    let count = measured.len() as u64;
    Stats {
        scans: count,
        first_day,
        span_days: first_day
            .map(|first| (today_ordinal - first + 1).max(0) as u32)
            .unwrap_or(0),
        average_bytes: if count > 0 {
            scanned_bytes / count
        } else {
            0
        },
        today: days.get(&today_ordinal).copied().unwrap_or(Day {
            ordinal: today_ordinal,
            ..Default::default()
        }),
        week: sum_days(&days, today_ordinal - 6, today_ordinal),
        previous_week: sum_days(&days, today_ordinal - 13, today_ordinal - 7),
        streak: activity.streak,
        streak_start: activity.streak_start,
        longest_streak: activity.longest,
        longest_start: activity.longest_start,
        longest_end: activity.longest_end,
        busiest: activity.busiest,
        active_days: days
            .range(start..=today_ordinal)
            .filter(|(_, day)| day.scans > 0)
            .count() as u32,
        measured_days,
        weeks,
        months,
        hours,
        peak_hour: peak(&hours),
        bands,
        weekdays,
        peak_weekday: peak(&weekdays),
        kinds,
        folders,
        exts,
        total_bytes: tree.size,
        total_files: tree.files,
        total_dirs: tree.dirs,
        average_file_size: if tree.files > 0 {
            tree.size / tree.files
        } else {
            0
        },
        empty_folders: index.empty.len() as u32,
        last_day: measured.last().map(|point| point.day),
        last_bytes: measured.last().map_or(0, |point| point.bytes),
        data_walked: scanned_bytes,
        largest_scan: measured.iter().map(|point| point.bytes).max(),
        last_timed,
        average_elapsed,
        timed_scans: timed.len() as u32,
    }
}

/// One history point in the terms the charts need.
struct Measured {
    day: i64,
    hour: usize,
    bytes: u64,
    files: u64,
    elapsed: f64,
}

/// One saved scan that recorded its duration.
#[derive(Clone, Copy, Debug)]
pub struct TimedScan {
    pub day: i64,
    pub bytes: u64,
    pub files: u64,
    pub elapsed: f64,
}

struct Activity {
    streak: u32,
    streak_start: Option<i64>,
    longest: u32,
    longest_start: Option<i64>,
    longest_end: Option<i64>,
    busiest: Option<Day>,
}

/// The streak and busiest-day numbers, computed from active days alone.
fn activity(days: &BTreeMap<i64, Day>, today: i64) -> Activity {
    let mut active: Vec<i64> = days
        .values()
        .filter(|day| day.scans > 0)
        .map(|day| day.ordinal)
        .collect();
    active.sort_unstable();

    let mut longest = 0u32;
    let mut longest_start = None;
    let mut longest_end = None;
    let mut run = 0u32;
    let mut previous: Option<i64> = None;
    for &day in &active {
        run = if previous == Some(day - 1) {
            run + 1
        } else {
            1
        };
        if run > longest {
            longest = run;
            longest_start = Some(day - run as i64 + 1);
            longest_end = Some(day);
        }
        previous = Some(day);
    }

    // A streak is still alive on the morning after the last scan; it only
    // breaks once a whole day has passed without one.
    let mut streak = 0u32;
    let mut cursor = if days.get(&today).is_some_and(|day| day.scans > 0) {
        today
    } else {
        today - 1
    };
    while days.get(&cursor).is_some_and(|day| day.scans > 0) {
        streak += 1;
        cursor -= 1;
    }
    let streak_start = (streak > 0).then_some(cursor + 1);

    let busiest = days
        .values()
        .filter(|day| day.scans > 0)
        .max_by(|left, right| {
            left.scans
                .cmp(&right.scans)
                .then_with(|| left.bytes.cmp(&right.bytes))
        })
        .copied();

    Activity {
        streak,
        streak_start,
        longest,
        longest_start,
        longest_end,
        busiest,
    }
}

fn sum_days(days: &BTreeMap<i64, Day>, from: i64, to: i64) -> Day {
    let mut sum = Day {
        ordinal: to,
        ..Default::default()
    };
    for (_, day) in days.range(from..=to) {
        sum.scans = sum.scans.saturating_add(day.scans);
        sum.bytes = sum.bytes.saturating_add(day.bytes);
        sum.files = sum.files.saturating_add(day.files);
    }
    sum
}

fn peak(values: &[u64]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (index, &value) in values.iter().enumerate() {
        if value > 0 && best.is_none_or(|current| value > values[current]) {
            best = Some(index);
        }
    }
    best
}

/// Fold a ranking into the rows the cards show, keeping the biggest `keep` and
/// putting the rest into one remainder row.
fn shares(
    mut rows: Vec<(String, u64, Option<Category>)>,
    total: u64,
    keep: usize,
    rest_label: &str,
) -> Vec<Share> {
    rows.retain(|row| row.1 > 0);
    rows.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    let total = total.max(1);
    let share = |label: String, bytes: u64, category: Option<Category>| Share {
        label,
        bytes,
        fraction: bytes as f64 / total as f64,
        category,
    };

    let shown = rows.len().min(keep);
    let shown_bytes: u64 = rows.iter().take(shown).map(|row| row.1).sum();
    let rest = total.saturating_sub(shown_bytes);
    let mut out: Vec<Share> = rows
        .into_iter()
        .take(shown)
        .map(|row| share(row.0, row.1, row.2))
        .collect();
    // Bytes no rows account for still belong on the bar: loose files at the
    // root and the extensions past the top list are the usual reasons.
    if rest > 0 {
        out.push(share(rest_label.to_string(), rest, None));
    }
    out
}

/// Heat level from the number of scans on one day.
///
/// Scan days are heavily skewed — most days hold a single walk — so the
/// buckets double rather than taking a ratio against the busiest day, which
/// would paint every ordinary day as the coldest shade.
fn level(scans: u64) -> u8 {
    match scans {
        0 => 0,
        1 => 1,
        2..=3 => 2,
        4..=7 => 3,
        _ => 4,
    }
}

/// Days since the Unix epoch for a proleptic Gregorian date.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = year - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let month = if month > 2 { month - 3 } else { month + 9 } as i32;
    let doy = (153 * month + 2) / 5 + day as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146_097 + doe as i64 - 719_468
}

/// The proleptic Gregorian date a day ordinal stands for.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        (year + (month <= 2) as i64) as i32,
        month as u32,
        day as u32,
    )
}

/// 0 is Sunday, matching the calendar rows.
fn weekday_of(ordinal: i64) -> usize {
    // 1970-01-01 was a Thursday.
    (ordinal + 4).rem_euclid(7) as usize
}

pub fn weekday_abbr(index: usize) -> &'static str {
    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][index.min(6)]
}

pub fn weekday_name(index: usize) -> &'static str {
    [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ][index.min(6)]
}

pub fn month_abbr(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

/// `7 Dec 2026`, for the header and the streak notes.
pub fn format_date(ordinal: i64) -> String {
    let (year, month, day) = civil_from_days(ordinal);
    format!("{day} {} {year}", month_abbr(month))
}

/// `Mon, 7 Dec 2026`, for the busiest-day note.
pub fn format_date_weekday(ordinal: i64) -> String {
    format!(
        "{}, {}",
        weekday_abbr(weekday_of(ordinal)),
        format_date(ordinal)
    )
}

/// `13–16 Nov 2026` for a streak, `13 Nov 2026` for a single day.
pub fn format_range(start: i64, end: i64) -> String {
    if start == end {
        return format_date(end);
    }
    let (sy, sm, sd) = civil_from_days(start);
    let (ey, em, ed) = civil_from_days(end);
    if sy == ey && sm == em {
        format!("{sd}–{ed} {} {ey}", month_abbr(sm))
    } else if sy == ey {
        format!("{sd} {} – {ed} {} {ey}", month_abbr(sm), month_abbr(em))
    } else {
        format!(
            "{sd} {} {sy} – {ed} {} {ey}",
            month_abbr(sm),
            month_abbr(em)
        )
    }
}

/// A scan duration: `<1 s`, `41 s`, `2 m 41 s`, `1 h 04 m`.
pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "—".to_string();
    }
    let total = seconds.round() as u64;
    if total == 0 {
        // A measured but tiny walk is not the same as an unrecorded one.
        return "<1 s".to_string();
    }
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours} h {minutes:02} m")
    } else if minutes > 0 {
        format!("{minutes} m {secs:02} s")
    } else {
        format!("{secs} s")
    }
}

/// A byte rate: `142 MB/s`.
pub fn format_rate(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second <= 0.0 {
        return "—".to_string();
    }
    format!(
        "{}/s",
        theme::format_bytes(bytes_per_second.round() as u64)
    )
}

/// A file rate: `3.1K/s`.
pub fn format_file_rate(files_per_second: f64) -> String {
    if !files_per_second.is_finite() || files_per_second <= 0.0 {
        return "—".to_string();
    }
    format!(
        "{}/s",
        theme::format_count(files_per_second.round() as u64)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_round_trip() {
        for (year, month, day) in [(1970, 1, 1), (2000, 2, 29), (2024, 12, 31), (2026, 12, 7)] {
            let ordinal = days_from_civil(year, month, day);
            assert_eq!(civil_from_days(ordinal), (year, month, day));
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn weekdays_match_the_calendar() {
        // 1970-01-01 was a Thursday, 2000-01-01 a Saturday and 2024-01-01 a
        // Monday. Getting these wrong would shift every calendar row.
        assert_eq!(weekday_abbr(weekday_of(days_from_civil(1970, 1, 1))), "Thu");
        assert_eq!(weekday_abbr(weekday_of(days_from_civil(2000, 1, 1))), "Sat");
        assert_eq!(weekday_abbr(weekday_of(days_from_civil(2024, 1, 1))), "Mon");
    }

    #[test]
    fn streaks_count_consecutive_active_days() {
        let mut days = BTreeMap::new();
        for ordinal in [98, 99, 100, 101, 102, 105] {
            days.insert(
                ordinal,
                Day {
                    ordinal,
                    scans: 1,
                    ..Default::default()
                },
            );
        }
        let report = activity(&days, 102);
        assert_eq!(report.streak, 5, "98 through 102 are one run");
        assert_eq!(report.streak_start, Some(98));
        assert_eq!(report.longest, 5);
        assert_eq!(report.longest_start, Some(98));
        assert_eq!(report.longest_end, Some(102));

        // The day after a run is still covered; two empty days are not.
        assert_eq!(activity(&days, 103).streak, 5);
        assert_eq!(activity(&days, 103).streak_start, Some(98));
        assert_eq!(activity(&days, 104).streak, 0);
        assert_eq!(activity(&days, 104).streak_start, None);
    }

    #[test]
    fn the_busiest_day_prefers_more_scans_then_more_bytes() {
        let mut days = BTreeMap::new();
        for (ordinal, scans, bytes) in [(10, 1, 999), (11, 3, 10), (12, 3, 20)] {
            days.insert(
                ordinal,
                Day {
                    ordinal,
                    scans,
                    bytes,
                    files: 0,
                },
            );
        }
        let busiest = activity(&days, 12).busiest.expect("a busiest day");
        assert_eq!(busiest.ordinal, 12, "the larger tie wins");
    }

    #[test]
    fn rolling_windows_add_the_right_days() {
        let mut days = BTreeMap::new();
        for ordinal in 1..=14 {
            days.insert(
                ordinal,
                Day {
                    ordinal,
                    scans: 1,
                    ..Default::default()
                },
            );
        }
        assert_eq!(sum_days(&days, 8, 14).scans, 7);
        assert_eq!(sum_days(&days, 1, 7).scans, 7);
        assert_eq!(sum_days(&days, 15, 20).scans, 0);
    }

    #[test]
    fn the_heat_level_doubles_with_the_scan_count() {
        // Fixed buckets keep one busy day from flattening the rest of the
        // year into a single shade.
        assert_eq!(level(0), 0);
        assert_eq!(level(1), 1);
        assert_eq!(level(3), 2);
        assert_eq!(level(4), 3);
        assert_eq!(level(8), 4);
        assert_eq!(level(40), 4);
    }

    #[test]
    fn a_long_ranking_gets_one_remainder_row() {
        let rows: Vec<(String, u64, Option<Category>)> = (0..10)
            .map(|index| (format!("row {index}"), 10 - index, None))
            .collect();
        let out = shares(rows, 100, 4, "Other");
        assert_eq!(out.len(), 5);
        assert_eq!(out[0].label, "row 0");
        assert_eq!(out[4].label, "Other");
        assert_eq!(out[4].bytes, 100 - (10 + 9 + 8 + 7));
        assert!((out[4].fraction - 0.66).abs() < 1e-9);
    }

    #[test]
    fn build_joins_history_and_the_current_scan() {
        use crate::model::Kind;
        use disk_scan::{Buckets, ExtHit};
        use std::sync::Arc;

        fn folder(name: &str, size: u64, files: u64) -> Arc<Node> {
            Arc::new(Node {
                name: name.to_string(),
                path: format!("/root/{name}"),
                size,
                files,
                dirs: 0,
                kind: Kind::Dir,
                children: Vec::new(),
            })
        }

        let tree = Node {
            name: "root".to_string(),
            path: "/root".to_string(),
            size: 100,
            files: 10,
            dirs: 2,
            kind: Kind::Dir,
            children: vec![folder("video", 70, 4), folder("photos", 20, 5)],
        };
        let mut buckets = Buckets::default();
        buckets.add(Category::Video, 70);
        buckets.add(Category::Images, 30);
        let index = ScanIndex {
            buckets,
            exts: vec![ExtHit {
                ext: "mkv".to_string(),
                bytes: 70,
                files: 1,
            }],
            ..Default::default()
        };
        let now = SystemTime::now();
        let history = vec![HistoryPoint {
            at: now,
            bytes: 100,
            files: 10,
            dirs: 2,
            elapsed: 12.0,
        }];
        let stats = build(&history, &tree, &index, now, Metric::Scans);

        assert_eq!(stats.scans, 1);
        assert_eq!(stats.today.scans, 1);
        assert_eq!(stats.weeks.len(), WEEKS);
        assert!(stats.weeks.iter().all(|week| week.len() == 7));
        assert_eq!(stats.folders[0].label, "video");
        assert!(stats.folders.iter().any(|share| share.label == "Other"));
        assert_eq!(stats.exts[0].label, ".mkv");
        assert_eq!(stats.kinds[0].label, "Video");
        assert_eq!(stats.busiest.map(|day| day.scans), Some(1));
        // Disk-composition facts.
        assert_eq!(stats.average_file_size, 10);
        assert_eq!(stats.average_elapsed, Some(12.0));
        assert_eq!(stats.last_timed.map(|scan| scan.elapsed), Some(12.0));
        assert_eq!(stats.data_walked, 100);
        assert_eq!(stats.largest_scan, Some(100));
        // Today was watched; days before the first saved scan were not.
        let cells: Vec<Cell> = stats
            .weeks
            .iter()
            .flatten()
            .flatten()
            .copied()
            .collect();
        assert!(cells.iter().any(|cell| cell.today && cell.measured));
        assert!(
            cells.iter().any(|cell| !cell.measured),
            "a day older than the history is unknown, not empty"
        );
        assert!(stats.measured_days >= 1);
    }

    #[test]
    fn ranges_durations_and_rates_read_like_a_person_wrote_them() {
        let nov13 = days_from_civil(2026, 11, 13);
        assert_eq!(format_range(nov13, nov13 + 3), "13–16 Nov 2026");
        assert_eq!(
            format_range(nov13, days_from_civil(2026, 12, 2)),
            "13 Nov – 2 Dec 2026"
        );
        assert_eq!(
            format_range(days_from_civil(2025, 12, 28), days_from_civil(2026, 1, 3)),
            "28 Dec 2025 – 3 Jan 2026"
        );
        assert_eq!(format_duration(41.2), "41 s");
        assert_eq!(format_duration(161.0), "2 m 41 s");
        assert_eq!(format_duration(3840.0), "1 h 04 m");
        assert_eq!(format_duration(0.001), "<1 s", "a measured tiny walk");
        assert_eq!(format_duration(0.0), "—");
        assert_eq!(format_rate(142.0 * 1024.0 * 1024.0), "142 MB/s");
    }
}
