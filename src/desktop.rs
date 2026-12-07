//! Application launcher — the real app-launcher job.
//!
//! Scans freedesktop `applications` dirs for `.desktop` files, parses the
//! fields needed to launch (`Name`, `Exec`, `Icon`, `NoDisplay`,
//! `Hidden`, `OnlyShowIn`/`NotShowIn`, `Terminal`), and provides fuzzy
//! matching + exec.
//!
//! Dirs scanned (XDG basedir order):
//!   $XDG_DATA_HOME/applications (~/.local/share/applications)
//!   each $XDG_DATA_DIRS/applications (/usr/local/share, /usr/share)
//!
//! User dir entries shadow system entries with the same desktop-file id.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Errors for launcher operations.
#[derive(Debug)]
pub enum LaunchError {
    Io(std::io::Error),
    NoMatch(String),
    Exec(String),
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "i/o error: {e}"),
            Self::NoMatch(q) => write!(f, "no application matches '{q}'"),
            Self::Exec(m) => write!(f, "exec error: {m}"),
        }
    }
}

impl std::error::Error for LaunchError {}

impl From<std::io::Error> for LaunchError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// One launchable application from a `.desktop` file.
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopApp {
    /// Desktop-file id (relative path minus .desktop, e.g. `firefox.desktop`).
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon: String,
    pub comment: String,
    pub categories: String,
    pub terminal: bool,
    /// Source .desktop file path (for shadowing/debug).
    pub source: PathBuf,
}

/// Minimal `.desktop` reader — first value wins per key, `[Desktop Entry]`
/// section only, `;`-lists kept raw, `%`-field codes preserved.
pub fn parse_desktop(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_entry = line.eq_ignore_ascii_case("[desktop entry]");
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        // Localized keys like Name[de] — keep only the base key.
        if k.contains('[') {
            continue;
        }
        map.entry(k.to_string())
            .or_insert_with(|| v.trim().to_string());
    }
    map
}

fn bool_field(map: &BTreeMap<String, String>, key: &str) -> bool {
    map.get(key)
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn str_field(map: &BTreeMap<String, String>, key: &str) -> String {
    map.get(key).cloned().unwrap_or_default()
}

/// Current desktop environment name for OnlyShowIn/NotShowIn filtering
/// (`$XDG_CURRENT_DESKTOP`, colon-separated list, e.g. "GNOME").
fn current_desktops() -> Vec<String> {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Should this app be visible in the current session?
fn visible_in_desktop(map: &BTreeMap<String, String>) -> bool {
    let desktops = current_desktops();
    if desktops.is_empty() {
        return true; // can't determine — show everything
    }
    let only = str_field(map, "OnlyShowIn");
    let not = str_field(map, "NotShowIn");
    let matches = |list: &str, negate: bool| -> bool {
        let entries: Vec<&str> = list
            .split(';')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if entries.is_empty() {
            return !negate; // empty OnlyShowIn -> visible; empty NotShowIn -> not excluded
        }
        entries
            .iter()
            .any(|e| desktops.iter().any(|d| d.eq_ignore_ascii_case(e)))
    };
    // OnlyShowIn non-empty and no match -> hidden
    if !only.is_empty() && !matches(&only, false) {
        return false;
    }
    // NotShowIn match -> hidden
    if !not.is_empty() && matches(&not, true) {
        return false;
    }
    true
}

/// Parse a `.desktop` file into a DesktopApp (None if hidden/noexec).
pub fn parse_app(path: &Path, id: &str, desktops_known: bool) -> Option<DesktopApp> {
    let text = fs::read_to_string(path).ok()?;
    let map = parse_desktop(&text);
    if bool_field(&map, "Hidden") || bool_field(&map, "NoDisplay") {
        return None;
    }
    if desktops_known && !visible_in_desktop(&map) {
        return None;
    }
    let exec = str_field(&map, "Exec");
    if exec.is_empty() {
        return None;
    }
    let name = {
        let n = str_field(&map, "Name");
        if n.is_empty() {
            id.trim_end_matches(".desktop").to_string()
        } else {
            n
        }
    };
    Some(DesktopApp {
        id: id.to_string(),
        name,
        exec,
        icon: str_field(&map, "Icon"),
        comment: str_field(&map, "Comment"),
        categories: str_field(&map, "Categories"),
        terminal: bool_field(&map, "Terminal"),
        source: path.to_path_buf(),
    })
}

/// freedesktop applications directories in priority order.
pub fn applications_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let p = PathBuf::from(xdg);
        if p.is_absolute() {
            dirs.push(p.join("applications"));
        }
    } else if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let xdg_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for d in xdg_dirs.split(':') {
        let d = d.trim();
        if !d.is_empty() {
            dirs.push(PathBuf::from(d).join("applications"));
        }
    }
    dirs
}

/// Scan all applications dirs; later (lower-priority) dirs only fill ids
/// not already claimed — user dir shadows system.
pub fn scan() -> Vec<DesktopApp> {
    let desktops_known = !current_desktops().is_empty();
    let mut seen = std::collections::HashSet::new();
    let mut apps = Vec::new();
    for dir in applications_dirs() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x != "desktop").unwrap_or(true) {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if seen.contains(&name) {
                continue;
            }
            if let Some(app) = parse_app(&p, &name, desktops_known) {
                seen.insert(name);
                apps.push(app);
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// Fuzzy score: subsequence match on lowercase name/id.
/// Returns None when `query` is not a subsequence of the haystack.
fn fuzzy_score(query: &str, haystack: &str) -> Option<i64> {
    let q: Vec<char> = query.chars().flat_map(|c| c.to_lowercase()).collect();
    let h: Vec<char> = haystack.chars().flat_map(|c| c.to_lowercase()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let mut qi = 0usize;
    let mut score = 0i64;
    let mut last = 0usize;
    let mut streak = 0i64;
    for (i, c) in h.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            // consecutive matches and word-start matches score higher
            let word_start =
                i == 0 || h[i - 1] == ' ' || h[i - 1] == '-' || h[i - 1] == '_' || h[i - 1] == '.';
            if i == last + 1 {
                streak += 1;
            } else {
                streak = 0;
            }
            score += 10 + streak * 5 + if word_start { 15 } else { 0 } - i as i64 / 100;
            last = i;
            qi += 1;
        }
    }
    if qi == q.len() {
        Some(score)
    } else {
        None
    }
}

/// Ranked search results: (app, score).
pub fn search<'a>(apps: &'a [DesktopApp], query: &str) -> Vec<(&'a DesktopApp, i64)> {
    let mut hits: Vec<(&DesktopApp, i64)> = apps
        .iter()
        .filter_map(|a| {
            let s_name = fuzzy_score(query, &a.name.to_lowercase()).unwrap_or(i64::MIN / 2);
            let s_id = fuzzy_score(query, &a.id.to_lowercase()).unwrap_or(i64::MIN / 2);
            let best = s_name.max(s_id);
            // exact substring fallback
            let sub = if a.name.to_lowercase().contains(&query.to_lowercase()) {
                best + 50
            } else {
                best
            };
            if sub == i64::MIN / 2
                || (sub < 0 && !a.name.to_lowercase().contains(&query.to_lowercase()))
            {
                None
            } else {
                Some((a, sub))
            }
        })
        .collect();
    hits.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.name.cmp(&b.0.name)));
    hits
}

/// Substitute Exec field codes: %f file, %F files, %u/%U urls, %i icon,
/// %c name, %k desktop file location, %% literal %. Others removed.
pub fn expand_exec(exec: &str, file: Option<&str>, url: Option<&str>) -> String {
    let mut out = String::new();
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some('f') => {
                if let Some(f) = file {
                    out.push_str(f);
                }
            }
            Some('F') => {
                if let Some(f) = file {
                    out.push_str(f);
                }
            }
            Some('u') | Some('U') => {
                if let Some(u) = url {
                    out.push_str(u);
                }
            }
            Some('i') | Some('c') | Some('k') => {} // icon/name/location: drop
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

/// Split an Exec line into argv honoring single/double quotes and
/// backslash escapes (desktop-entry spec quoting).
pub fn split_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_s = false;
    let mut in_d = false;
    let mut has = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if !in_s => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '\'' if !in_d => {
                in_s = !in_s;
                has = true;
            }
            '"' if !in_s => {
                in_d = !in_d;
                has = true;
            }
            c if c.is_whitespace() && !in_s && !in_d => {
                if has || !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        args.push(cur);
    }
    args
}

/// Launch an app by id or exact name. Spawns detached; terminal apps
/// inherit stdio.
pub fn launch(app: &DesktopApp, file: Option<&str>, url: Option<&str>) -> Result<(), LaunchError> {
    let expanded = expand_exec(&app.exec, file, url);
    let argv = split_exec(&expanded);
    if argv.is_empty() {
        return Err(LaunchError::Exec(format!("empty exec for {}", app.id)));
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if app.terminal {
        // keep stdio for terminal apps
    } else {
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| LaunchError::Exec(format!("{}: {e}", argv[0])))
}

/// Find an app by id (with or without .desktop) or exact name.
pub fn find_app<'a>(apps: &'a [DesktopApp], key: &str) -> Option<&'a DesktopApp> {
    let key_l = key.to_lowercase();
    apps.iter().find(|a| {
        a.id.eq_ignore_ascii_case(key)
            || a.id.eq_ignore_ascii_case(&format!("{key}.desktop"))
            || a.name.eq_ignore_ascii_case(key)
            || a.id.to_lowercase() == key_l
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_desktop_fields() {
        // Arrange
        let text = "[Desktop Entry]\nType=Application\nName=Foo Bar\nExec=foo --flag %U\nIcon=foo\nCategories=Utility;\nNoDisplay=false\nName[de]=Foo DE\n";

        // Act
        let map = parse_desktop(text);

        // Assert
        assert_eq!(map.get("Name").unwrap(), "Foo Bar");
        assert_eq!(map.get("Exec").unwrap(), "foo --flag %U");
        assert!(!map.contains_key("Name[de]"));
    }

    #[test]
    fn test_fuzzy_subsequence() {
        // Arrange + Act + Assert
        assert!(fuzzy_score("ff", "firefox").is_some());
        assert!(fuzzy_score("fbr", "firefox-browser").is_some());
        assert!(fuzzy_score("xyz", "firefox").is_none());
    }

    #[test]
    fn test_expand_exec_codes() {
        // Arrange + Act + Assert
        assert_eq!(
            expand_exec("app %f %U %%", Some("/tmp/a.txt"), Some("https://x")),
            "app /tmp/a.txt https://x %"
        );
        assert_eq!(expand_exec("app %i %c", None, None), "app  ");
    }

    #[test]
    fn test_split_exec_quotes() {
        // Arrange + Act + Assert
        let v = split_exec("foo --opt='a b' \"c d\" plain");
        assert_eq!(v, vec!["foo", "--opt=a b", "c d", "plain"]);
    }

    #[test]
    fn test_search_ranking() {
        // Arrange
        let apps = vec![
            DesktopApp {
                id: "firefox.desktop".into(),
                name: "Firefox".into(),
                exec: "firefox %u".into(),
                icon: String::new(),
                comment: String::new(),
                categories: String::new(),
                terminal: false,
                source: PathBuf::new(),
            },
            DesktopApp {
                id: "fbreader.desktop".into(),
                name: "FbReader".into(),
                exec: "fbreader".into(),
                icon: String::new(),
                comment: String::new(),
                categories: String::new(),
                terminal: false,
                source: PathBuf::new(),
            },
        ];

        // Act
        let hits = search(&apps, "firefox");

        // Assert
        assert_eq!(hits[0].0.name, "Firefox");
    }
}
