//! Folder exclusion patterns for the walker.
//!
//! A pattern is a folder name or a path. A bare name matches any folder with
//! that name; `*` and `?` match inside one name; a pattern with a separator
//! matches the end of a folder's path; an absolute path without wildcards
//! matches that one folder. Matching follows the platform's path rules:
//! case-insensitive on Windows and macOS, case-sensitive elsewhere.

use std::path::Path;

#[cfg(any(windows, target_os = "macos"))]
const CASE_INSENSITIVE: bool = true;
#[cfg(not(any(windows, target_os = "macos")))]
const CASE_INSENSITIVE: bool = false;

/// Folders the walk should not enter.
///
/// Built once per scan from the user's list, then shared read-only by every
/// worker thread.
#[derive(Clone, Debug, Default)]
pub struct Excludes {
    rules: Vec<Rule>,
}

impl Excludes {
    /// Build the list from user text. Empty lines and lines starting with `#`
    /// are comments, and surrounding whitespace is ignored.
    pub fn new<I, S>(patterns: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut rules = Vec::new();
        for pattern in patterns {
            if let Some(rule) = Rule::parse(pattern.as_ref()) {
                rules.push(rule);
            }
        }
        Excludes { rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Whether `dir` itself is excluded.
    ///
    /// The walk asks this before descending, so an excluded folder takes its
    /// whole subtree with it: those files never reach the tree or the index.
    pub fn matches(&self, dir: &Path) -> bool {
        if self.rules.is_empty() {
            return false;
        }
        let full = normalise(&fold(&dir.to_string_lossy()));
        let parts: Vec<&str> = full.split('/').filter(|part| !part.is_empty()).collect();
        self.rules.iter().any(|rule| rule.matches(&full, &parts))
    }
}

#[derive(Clone, Debug)]
struct Rule {
    /// The pattern's components, used as a suffix of the folder's path.
    parts: Vec<String>,
    /// A whole path that names one folder exactly, when the pattern contains
    /// no wildcard. Comparing the complete path keeps an absolute pattern from
    /// also matching an unrelated folder that happens to share its tail.
    whole: Option<String>,
}

impl Rule {
    fn parse(text: &str) -> Option<Rule> {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        let folded = normalise(&fold(trimmed));
        let has_wildcard = folded.contains(['*', '?']);
        if is_absolute(trimmed) && !has_wildcard {
            let whole = folded.trim_end_matches('/').to_string();
            if whole.is_empty() {
                return None;
            }
            return Some(Rule {
                parts: Vec::new(),
                whole: Some(whole),
            });
        }
        let parts: Vec<String> = folded
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        if parts.is_empty() {
            return None;
        }
        Some(Rule { parts, whole: None })
    }

    fn matches(&self, full: &str, path_parts: &[&str]) -> bool {
        if let Some(whole) = &self.whole {
            return full.trim_end_matches('/') == whole;
        }
        if self.parts.len() > path_parts.len() {
            return false;
        }
        let offset = path_parts.len() - self.parts.len();
        self.parts
            .iter()
            .enumerate()
            .all(|(index, part)| glob_matches(part, path_parts[offset + index]))
    }
}

fn fold(text: &str) -> String {
    if CASE_INSENSITIVE {
        text.to_lowercase()
    } else {
        text.to_string()
    }
}

/// Separators are normalised to `/` so a pattern written the other way on
/// Windows, or copied from a URL, still matches.
fn normalise(text: &str) -> String {
    text.replace('\\', "/")
}

fn is_absolute(text: &str) -> bool {
    if text.starts_with('/') || text.starts_with('\\') {
        return true;
    }
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(drive), Some(':')) if drive.is_ascii_alphabetic()
    )
}

/// Whether one path component matches one pattern component.
///
/// `*` matches any run of characters inside the component and `?` matches one
/// character; neither crosses a separator because both sides are single
/// components already.
fn glob_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<usize> = None;
    let mut star_text = 0;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            star_text = t;
        } else if let Some(s) = star {
            p = s + 1;
            star_text += 1;
            t = star_text;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_name_matches_any_folder_of_that_name() {
        let excludes = Excludes::new(["node_modules"]);
        assert!(excludes.matches(Path::new("/work/app/node_modules")));
        assert!(excludes.matches(Path::new("/node_modules")));
        assert!(!excludes.matches(Path::new("/work/app/node_modules-old")));
        assert!(!excludes.matches(Path::new("/work/app")));
        assert_eq!(excludes.len(), 1);
    }

    #[test]
    fn wildcards_match_inside_one_name() {
        let excludes = Excludes::new(["cache*", "log?"]);
        assert!(excludes.matches(Path::new("/data/caches")));
        assert!(excludes.matches(Path::new("/data/CacheData")));
        assert!(excludes.matches(Path::new("/data/logs")));
        assert!(!excludes.matches(Path::new("/data/log")));
        assert!(!excludes.matches(Path::new("/data/cache/nested")));
    }

    #[test]
    fn a_path_pattern_matches_the_end_of_the_path() {
        let excludes = Excludes::new(["app/node_modules"]);
        assert!(excludes.matches(Path::new("/work/app/node_modules")));
        assert!(excludes.matches(Path::new("/elsewhere/app/node_modules")));
        assert!(!excludes.matches(Path::new("/work/node_modules")));
        assert!(!excludes.matches(Path::new("/work/app/node_modules/pkg")));
    }

    #[test]
    fn an_absolute_path_matches_only_that_folder() {
        let excludes = Excludes::new(["/work/build"]);
        assert!(excludes.matches(Path::new("/work/build")));
        assert!(excludes.matches(Path::new("/work/build/")));
        assert!(!excludes.matches(Path::new("/work/build2")));
        assert!(!excludes.matches(Path::new("/other/work/build")));
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_path_is_compared_whole() {
        let excludes = Excludes::new([r"C:\Windows\WinSxS"]);
        assert!(excludes.matches(Path::new(r"C:\Windows\WinSxS")));
        assert!(excludes.matches(Path::new(r"c:\windows\winsxs")));
        assert!(!excludes.matches(Path::new(r"D:\Windows\WinSxS")));
    }

    #[test]
    fn case_follows_the_platform() {
        let excludes = Excludes::new(["Cache"]);
        let upper = Path::new("/data/CACHE");
        if cfg!(any(windows, target_os = "macos")) {
            assert!(excludes.matches(upper));
        } else {
            assert!(!excludes.matches(upper));
        }
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let excludes = Excludes::new(["", "   ", "# a note", "  build  "]);
        assert_eq!(excludes.len(), 1);
        assert!(excludes.matches(Path::new("/work/build")));
    }

    #[test]
    fn an_empty_list_matches_nothing() {
        let excludes = Excludes::new(Vec::<String>::new());
        assert!(excludes.is_empty());
        assert!(!excludes.matches(Path::new("/anything")));
    }
}
