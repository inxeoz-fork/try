//! Directory discovery, scoring, naming, and git URI parsing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::fuzzy::{fuzzy_match, Entry, Match};

pub fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn now_date_prefix() -> String {
    // Local date, matching Ruby Time.now.strftime("%Y-%m-%d")
    let secs = unix_now() as i64;
    let local = localtime(secs);
    format!("{:04}-{:02}-{:02}", local.0, local.1, local.2)
}

fn localtime(secs: i64) -> (i32, u32, u32) {
    extern "C" {
        fn localtime_r(t: *const i64, result: *mut Tm) -> *mut Tm;
    }
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: i64,
        tm_zone: *const u8,
    }
    let mut tm = Tm {
        tm_sec: 0, tm_min: 0, tm_hour: 0, tm_mday: 0, tm_mon: 0, tm_year: 0,
        tm_wday: 0, tm_yday: 0, tm_isdst: 0, tm_gmtoff: 0, tm_zone: std::ptr::null(),
    };
    unsafe { localtime_r(&secs, &mut tm); }
    (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32)
}

#[derive(Clone)]
pub struct Trial {
    pub basename: String,
    pub path: String,
    pub is_symlink: bool,
    pub mtime: f64,
    pub base_score: f64,
}

pub fn load_all_tries(base_path: &str) -> Vec<Trial> {
    let now = unix_now();
    let mut tries = Vec::new();
    let entries = match fs::read_dir(base_path) {
        Ok(e) => e,
        Err(_) => return tries,
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') { continue; }
        let meta = match fs::metadata(entry.path()) {
            Ok(m) if m.is_dir() => m,
            _ => continue,
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(now);
        let hours_since = (now - mtime) / 3600.0;
        let mut base_score = 3.0 / (hours_since + 1.0).sqrt();
        if has_date_prefix(&name) { base_score += 2.0; }
        let symlink_meta = fs::symlink_metadata(entry.path());
        let is_symlink = symlink_meta.map(|m| m.file_type().is_symlink()).unwrap_or(false);
        let path = if is_symlink {
            fs::canonicalize(entry.path())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| entry.path().to_string_lossy().into_owned())
        } else {
            entry.path().to_string_lossy().into_owned()
        };
        tries.push(Trial { basename: name, path, is_symlink, mtime, base_score });
    }
    tries
}

pub fn has_date_prefix(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 11 && b[4] == b'-' && b[7] == b'-' && b[10] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

pub fn strip_date_prefix(name: &str) -> &str {
    if has_date_prefix(name) { &name[11..] } else { name }
}

pub fn rank_tries(tries: &[Trial], query: &str, max_results: usize) -> Vec<(Match, Trial)> {
    let entries: Vec<Entry> = tries
        .iter()
        .map(|t| Entry { text: t.basename.clone(), base_score: t.base_score })
        .collect();
    fuzzy_match(&entries, query)
        .into_iter()
        .take(max_results)
        .map(|m| {
            let trial = tries.iter().find(|t| t.basename == m.text).cloned().unwrap();
            (m, trial)
        })
        .collect()
}

pub fn format_relative_time(mtime: f64) -> String {
    let seconds = (unix_now() - mtime).max(0.0);
    let minutes = seconds / 60.0;
    let hours = minutes / 60.0;
    let days = hours / 24.0;
    if seconds < 60.0 {
        "just now".to_string()
    } else if minutes < 60.0 {
        format!("{}m ago", minutes as i64)
    } else if hours < 24.0 {
        format!("{}h ago", hours as i64)
    } else if days < 7.0 {
        format!("{}d ago", days as i64)
    } else {
        format!("{}w ago", (days / 7.0) as i64)
    }
}

#[derive(Debug, Clone)]
pub struct GitUri {
    pub user: String,
    pub repo: String,
}

pub fn strip_git_suffix(uri: &str) -> &str {
    uri.strip_suffix(".git").unwrap_or(uri)
}

pub fn parse_git_uri(uri: &str) -> Option<GitUri> {
    let u = strip_git_suffix(uri);
    if let Some(rest) = u.strip_prefix("https://github.com/").or_else(|| u.strip_prefix("http://github.com/")) {
        let mut it = rest.splitn(2, '/');
        let user = it.next()?.to_string();
        let repo = it.next()?.split('/').next()?.to_string();
        return Some(GitUri { user, repo });
    }
    if let Some(rest) = u.strip_prefix("git@github.com:") {
        let mut it = rest.splitn(2, '/');
        let user = it.next()?.to_string();
        let repo = it.next()?.split('/').next()?.to_string();
        return Some(GitUri { user, repo });
    }
    // https?://host/user/repo...
    if u.starts_with("https://") || u.starts_with("http://") {
        let rest = u.split_once("://")?.1;
        let mut it = rest.splitn(3, '/');
        let _host = it.next()?;
        let user = it.next()?.to_string();
        let repo = it.next()?.split('/').next()?.to_string();
        if !_host.is_empty() && !user.is_empty() && !repo.is_empty() {
            return Some(GitUri { user, repo });
        }
    }
    // git@host:user/path...
    if let Some(rest) = u.strip_prefix("git@") {
        if let Some((_host, tail)) = rest.split_once(':') {
            let mut it = tail.splitn(2, '/');
            let user = it.next()?.to_string();
            let path = it.next()?;
            let repo = Path::new(path).file_name()?.to_string_lossy().into_owned();
            return Some(GitUri { user, repo });
        }
    }
    // ssh://user@host/user/repo...
    if let Some(rest) = u.strip_prefix("ssh://") {
        if let Some((_, tail)) = rest.split_once('@') {
            let mut it = tail.splitn(3, '/');
            let _host = it.next()?;
            let user = it.next()?.to_string();
            let path = it.next()?;
            let repo = Path::new(path).file_name()?.to_string_lossy().into_owned();
            return Some(GitUri { user, repo });
        }
    }
    // user@host:path...
    if let Some((user, tail)) = u.split_once('@') {
        if !user.is_empty() && !user.contains('/') && !user.contains(':') {
            if let Some((host, path)) = tail.split_once(':') {
                if !host.is_empty() {
                    let repo = Path::new(path).file_name()?.to_string_lossy().into_owned();
                    return Some(GitUri { user: user.to_string(), repo });
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct PrDetails {
    pub user: String,
    pub repo: String,
    pub pr_id: String,
    pub git_uri: String,
}

pub fn github_pr_details(uri: &str) -> Option<PrDetails> {
    let u = uri.strip_prefix("https://github.com/")
        .or_else(|| uri.strip_prefix("http://github.com/"))
        .or_else(|| uri.strip_prefix("https://www.github.com/"))
        .or_else(|| uri.strip_prefix("http://www.github.com/"))?;
    let u = u.strip_suffix('/').unwrap_or(u);
    let parts: Vec<&str> = u.split('/').collect();
    if parts.len() != 4 || parts[2] != "pull" || parts[3].is_empty() || !parts[3].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let repo = strip_git_suffix(parts[1]).to_string();
    Some(PrDetails {
        user: parts[0].to_string(),
        repo: repo.clone(),
        pr_id: parts[3].to_string(),
        git_uri: format!("https://github.com/{}/{}.git", parts[0], repo),
    })
}

pub fn generate_clone_directory_name(git_uri: &str, custom_name: Option<&str>) -> Option<String> {
    if let Some(name) = custom_name {
        if !name.is_empty() { return Some(name.to_string()); }
    }
    let parsed = github_pr_details(git_uri)
        .map(|p| (p.user, p.repo))
        .or_else(|| parse_git_uri(git_uri).map(|p| (p.user, p.repo)))?;
    Some(format!("{}-{}-{}", now_date_prefix(), parsed.0, parsed.1))
}

pub fn is_git_uri(arg: &str) -> bool {
    arg.starts_with("https://") || arg.starts_with("http://") || arg.starts_with("git@")
        || arg.contains("github.com") || arg.contains("gitlab.com") || arg.ends_with(".git")
}

pub fn unique_dir_name(tries_path: &str, dir_name: &str) -> String {
    if !Path::new(tries_path).join(dir_name).exists() {
        return dir_name.to_string();
    }
    let mut i = 2;
    loop {
        let candidate = format!("{}-{}", dir_name, i);
        if !Path::new(tries_path).join(&candidate).exists() {
            return candidate;
        }
        i += 1;
    }
}

pub fn resolve_unique_name_with_versioning(tries_path: &str, date_prefix: &str, base: &str) -> String {
    let initial = format!("{}-{}", date_prefix, base);
    if !Path::new(tries_path).join(&initial).exists() {
        return base.to_string();
    }
    // Split trailing digits
    let split = base.rfind(|c: char| !c.is_ascii_digit()).map(|i| i + 1).unwrap_or(0);
    if split < base.len() {
        let stem = &base[..split];
        let mut n: u64 = base[split..].parse().unwrap_or(0);
        loop {
            n += 1;
            let candidate = format!("{}{}", stem, n);
            if !Path::new(tries_path).join(format!("{}-{}", date_prefix, candidate)).exists() {
                return candidate;
            }
        }
    }
    let full = unique_dir_name(tries_path, &initial);
    full.strip_prefix(&format!("{}-", date_prefix)).unwrap_or(&full).to_string()
}

pub fn worktree_path(tries_path: &str, repo_dir: &str, custom_name: Option<&str>) -> String {
    let base = match custom_name {
        Some(n) if !n.trim().is_empty() => n.split_whitespace().collect::<Vec<_>>().join("-"),
        _ => fs::canonicalize(repo_dir)
            .map(|p| PathBuf::from(p).file_name().unwrap_or_default().to_string_lossy().into_owned())
            .unwrap_or_else(|_| Path::new(repo_dir).file_name().unwrap_or_default().to_string_lossy().into_owned()),
    };
    let date = now_date_prefix();
    let base = resolve_unique_name_with_versioning(tries_path, &date, &base);
    Path::new(tries_path).join(format!("{}-{}", date, base)).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_uri_forms() {
        assert_eq!(parse_git_uri("https://github.com/tobi/try.git").unwrap().repo, "try");
        assert_eq!(parse_git_uri("git@github.com:user/myrepo.git").unwrap().repo, "myrepo");
        assert_eq!(parse_git_uri("ssh://git@git_host:port/user/customsshrepo.git").unwrap().repo, "customsshrepo");
        assert_eq!(parse_git_uri("deploy@git.example.com:src/team/project.git").unwrap().repo, "project");
        assert!(parse_git_uri("not a uri").is_none());
    }

    #[test]
    fn pr_url_details() {
        let pr = github_pr_details("https://github.com/tobi/try/pull/124").unwrap();
        assert_eq!(pr.git_uri, "https://github.com/tobi/try.git");
        assert_eq!(pr.pr_id, "124");
    }

    #[test]
    fn date_prefix_detection() {
        assert!(has_date_prefix("2025-11-01-alpha"));
        assert!(!has_date_prefix("2025-11-01alpha"));
        assert_eq!(strip_date_prefix("2025-11-01-alpha"), "alpha");
    }
}
