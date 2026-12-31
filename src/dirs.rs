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
        .map(|t| Entry {
            text: strip_date_prefix(&t.basename).to_string(),
            base_score: 0.0,
        })
        .collect();
    let offset = |t: &Trial| if has_date_prefix(&t.basename) { 11 } else { 0 };
    let mut ranked: Vec<(Match, Trial)> = Vec::new();
    for (entry, trial) in entries.iter().zip(tries.iter()) {
        let m = match fuzzy_match(std::slice::from_ref(entry), query).into_iter().next() {
            Some(m) => m,
            None => continue,
        };
        let positions = m.positions.iter().map(|p| p + offset(trial)).collect();
        ranked.push((Match {
            text: trial.basename.clone(),
            positions,
            score: m.score + trial.base_score * 0.001,
        }, trial.clone()));
    }
    ranked.sort_by(|a, b| b.0.score.total_cmp(&a.0.score));
    ranked.truncate(max_results);
    ranked
}

pub fn rank_by_title(tries: &[Trial], query: &str) -> Vec<(f64, String)> {
    let entries: Vec<Entry> = tries
        .iter()
        .map(|t| Entry {
            text: strip_date_prefix(&t.basename).to_string(),
            base_score: 0.0,
        })
        .collect();
    fuzzy_match(&entries, query)
        .into_iter()
        .map(|m| (m.score, m.text))
        .collect()
}

pub fn has_exact_title(tries: &[Trial], query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() { return false; }
    tries.iter().any(|t| strip_date_prefix(&t.basename).to_lowercase() == q)
}

pub fn title_similarity(basename: &str, query: &str) -> f64 {
    let entries = [Entry { text: strip_date_prefix(basename).to_string(), base_score: 0.0 }];
    fuzzy_match(&entries, query)
        .into_iter()
        .next()
        .map(|m| m.score)
        .unwrap_or(0.0)
}

pub fn best_title_match(tries: &[Trial], query: &str) -> Option<(f64, Trial)> {
    let entries: Vec<Entry> = tries
        .iter()
        .map(|t| Entry { text: strip_date_prefix(&t.basename).to_string(), base_score: 0.0 })
        .collect();
    let best = fuzzy_match(&entries, query).into_iter().next()?;
    let trial = tries.iter().find(|t| strip_date_prefix(&t.basename) == best.text)?.clone();
    Some((best.score, trial))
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
    pub user: Option<String>,
    pub repo: String,
}

pub fn strip_git_suffix(uri: &str) -> &str {
    uri.strip_suffix(".git").unwrap_or(uri)
}

fn sanitize_name_part(s: &str) -> String {
    strip_git_suffix(s.trim_end_matches('/'))
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn path_segments(path: &str) -> Vec<&str> {
    path.trim_end_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect()
}

fn local_git_info(path: &str) -> Option<GitUri> {
    let clean = path.trim_end_matches('/');
    let clean = clean.strip_suffix("/.git").unwrap_or(clean);
    let base = std::path::Path::new(clean).file_name()?.to_string_lossy();
    let repo = sanitize_name_part(&base);
    if repo.is_empty() || repo == "." || repo == ".." {
        return None;
    }
    Some(GitUri { user: None, repo })
}

fn has_url_scheme(s: &str) -> bool {
    match s.split_once("://") {
        Some((scheme, _)) => {
            !scheme.is_empty()
                && scheme.chars().all(|c| {
                    c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.'
                })
        }
        None => false,
    }
}

/// True for plain filesystem paths (as opposed to URLs, SCP-style SSH, or file://).
/// Local git clones ignore --depth unless --no-local is passed, so the clone
/// script adds --no-local for these sources.
pub fn local_git_path(uri: &str) -> bool {
    if uri.starts_with("file:") || has_url_scheme(uri) {
        return false;
    }
    if let Some((prefix, _)) = uri.split_once(':') {
        let host = prefix.rsplit_once('@').map(|(_, h)| h).unwrap_or(prefix);
        if !host.is_empty() && !host.contains('/') && !host.chars().any(char::is_whitespace) {
            return false;
        }
    }
    true
}

pub fn clone_source(uri: &str) -> String {
    if uri == "~" || uri.starts_with("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return uri.replacen('~', &home, 1);
    }
    uri.to_string()
}

pub fn clone_depth_flags(uri: &str) -> &'static str {
    if local_git_path(uri) {
        "--depth 1 --no-local"
    } else {
        "--depth 1"
    }
}

pub fn parse_git_uri(uri: &str) -> Option<GitUri> {
    let raw = uri.trim();
    if raw.is_empty() {
        return None;
    }

    // file:///path/to/repo, file://localhost/path/to/repo, file:/path/to/repo
    if let Some(rest) = raw.strip_prefix("file:") {
        let path = if let Some(after_slashes) = rest.strip_prefix("//") {
            match after_slashes.find('/') {
                Some(idx) => &after_slashes[idx..],
                None => "",
            }
        } else {
            rest
        };
        return local_git_info(path);
    }

    // scheme://[user@]host/path/to/repo (https, http, ssh, git, ...)
    if has_url_scheme(raw) {
        let after_scheme = raw.split_once("://")?.1;
        let without_user = after_scheme.split_once('@').map(|(_, h)| h).unwrap_or(after_scheme);
        let (host, path) = without_user.split_once('/')?;
        if host.is_empty() {
            return None;
        }
        let segments = path_segments(path);
        let repo = sanitize_name_part(segments.last()?);
        if repo.is_empty() {
            return None;
        }
        let host_lower = host.to_ascii_lowercase();
        let azure = host_lower == "dev.azure.com"
            || host_lower == "ssh.dev.azure.com"
            || host_lower.ends_with(".visualstudio.com");
        let mut user_seg: Option<&str> = None;
        if azure {
            if let Some(idx) = segments.iter().position(|s| *s == "_git") {
                if idx >= 1 {
                    user_seg = Some(segments[idx - 1]);
                }
            }
            if user_seg.is_none() && segments.len() >= 3 && segments[0] == "v3" {
                user_seg = Some(segments[segments.len() - 2]);
            }
        }
        let user = user_seg
            .or_else(|| if segments.len() >= 2 { Some(segments[0]) } else { None })
            .map(sanitize_name_part)
            .filter(|s| !s.is_empty());
        return Some(GitUri { user, repo });
    }

    // SCP-style SSH: [user@]host:path/to/repo
    if let Some((prefix, path)) = raw.split_once(':') {
        let (user_part, host) = match prefix.rsplit_once('@') {
            Some((u, h)) => (Some(u), h),
            None => (None, prefix),
        };
        if !host.is_empty() && !host.contains('/') && !host.chars().any(char::is_whitespace) {
            let segments = path_segments(path);
            let repo = sanitize_name_part(segments.last()?);
            if repo.is_empty() {
                return None;
            }
            let user_seg = if host.eq_ignore_ascii_case("ssh.dev.azure.com")
                && segments.len() >= 3
                && segments[0] == "v3"
            {
                Some(segments[segments.len() - 2])
            } else if let Some(u) = user_part {
                if u != "git" {
                    Some(u)
                } else if segments.len() >= 2 {
                    Some(segments[0])
                } else {
                    None
                }
            } else if segments.len() >= 2 {
                Some(segments[0])
            } else {
                None
            };
            let user = user_seg
                .map(sanitize_name_part)
                .filter(|s| !s.is_empty());
            return Some(GitUri { user, repo });
        }
    }

    // Plain local path
    if raw.starts_with('/')
        || raw.starts_with("./")
        || raw.starts_with("../")
        || raw.starts_with('~')
        || raw.ends_with(".git")
        || std::path::Path::new(raw).is_dir()
    {
        let expanded = clone_source(raw);
        return local_git_info(&expanded);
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
        .map(|p| (Some(p.user), p.repo))
        .or_else(|| parse_git_uri(git_uri).map(|p| (p.user, p.repo)))?;
    let prefix = now_date_prefix();
    Some(match parsed.0 {
        Some(user) if !user.is_empty() => format!("{}-{}-{}", prefix, user, parsed.1),
        _ => format!("{}-{}", prefix, parsed.1),
    })
}

pub fn is_git_uri(arg: &str) -> bool {
    arg.starts_with("https://") || arg.starts_with("http://") || arg.starts_with("ssh://")
        || arg.starts_with("git://") || arg.starts_with("file:") || arg.starts_with("git@")
        || arg.starts_with('/') || arg.starts_with("./") || arg.starts_with("../")
        || arg.starts_with('~') || arg.contains("github.com") || arg.contains("gitlab.com")
        || arg.ends_with(".git")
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
    fn azure_devops_uris() {
        let https = parse_git_uri("https://dev.azure.com/myorg/myproject/_git/myrepo").unwrap();
        assert_eq!(https.user.as_deref(), Some("myproject"));
        assert_eq!(https.repo, "myrepo");

        let user_https = parse_git_uri("https://me@dev.azure.com/myorg/myproject/_git/myrepo.git").unwrap();
        assert_eq!(user_https.user.as_deref(), Some("myproject"));
        assert_eq!(user_https.repo, "myrepo");

        let ssh = parse_git_uri("git@ssh.dev.azure.com:v3/myorg/myproject/myrepo").unwrap();
        assert_eq!(ssh.user.as_deref(), Some("myproject"));
        assert_eq!(ssh.repo, "myrepo");

        let ssh_url = parse_git_uri("ssh://git@ssh.dev.azure.com/v3/myorg/myproject/myrepo").unwrap();
        assert_eq!(ssh_url.user.as_deref(), Some("myproject"));
        assert_eq!(ssh_url.repo, "myrepo");

        let old_https = parse_git_uri("https://myorg.visualstudio.com/myproject/_git/myrepo").unwrap();
        assert_eq!(old_https.user.as_deref(), Some("myproject"));
        assert_eq!(old_https.repo, "myrepo");
    }

    #[test]
    fn custom_host_uris() {
        let short = parse_git_uri("https://git.example.com/repo.git").unwrap();
        assert_eq!(short.user, None);
        assert_eq!(short.repo, "repo");

        let port = parse_git_uri("https://git.example.com:8443/team/repo.git/").unwrap();
        assert_eq!(port.user.as_deref(), Some("team"));
        assert_eq!(port.repo, "repo");

        let git_proto = parse_git_uri("git://git.example.com/org/repo.git").unwrap();
        assert_eq!(git_proto.user.as_deref(), Some("org"));
        assert_eq!(git_proto.repo, "repo");

        let ssh_single = parse_git_uri("ssh://git@git.example.com:2222/repo.git").unwrap();
        assert_eq!(ssh_single.user, None);
        assert_eq!(ssh_single.repo, "repo");
    }

    #[test]
    fn local_repo_paths() {
        let abs = parse_git_uri("/home/user/src/myrepo.git").unwrap();
        assert_eq!(abs.user, None);
        assert_eq!(abs.repo, "myrepo");

        let rel = parse_git_uri("./myrepo").unwrap();
        assert_eq!(rel.repo, "myrepo");

        let file = parse_git_uri("file:///home/user/src/myrepo").unwrap();
        assert_eq!(file.user, None);
        assert_eq!(file.repo, "myrepo");

        let file_localhost = parse_git_uri("file://localhost/home/user/src/myrepo.git").unwrap();
        assert_eq!(file_localhost.repo, "myrepo");

        let dot_git = parse_git_uri("/home/user/src/myrepo/.git").unwrap();
        assert_eq!(dot_git.repo, "myrepo");

        assert!(is_git_uri("/home/user/src/myrepo"));
        assert!(is_git_uri("./myrepo"));
        assert!(is_git_uri("~/src/myrepo"));
        assert!(is_git_uri("file:///home/user/src/myrepo"));
        assert!(is_git_uri("ssh://git@host/org/repo.git"));
        assert!(!is_git_uri("myproject"));
    }

    #[test]
    fn clone_depth_and_source() {
        assert_eq!(clone_depth_flags("https://dev.azure.com/o/p/_git/r"), "--depth 1");
        assert_eq!(clone_depth_flags("git@github.com:u/r.git"), "--depth 1");
        assert_eq!(clone_depth_flags("file:///tmp/r"), "--depth 1");
        assert_eq!(clone_depth_flags("/tmp/r"), "--depth 1 --no-local");
        assert_eq!(clone_depth_flags("./r"), "--depth 1 --no-local");
        assert_eq!(clone_source("~/src/r"), format!("{}/src/r", std::env::var("HOME").unwrap_or_default()));
    }

    #[test]
    fn clone_directory_names() {
        let prefix = now_date_prefix();
        assert_eq!(
            generate_clone_directory_name("https://dev.azure.com/o/project/_git/repo", None),
            Some(format!("{}-project-repo", prefix))
        );
        assert_eq!(
            generate_clone_directory_name("https://git.example.com/solo.git", None),
            Some(format!("{}-solo", prefix))
        );
        assert_eq!(
            generate_clone_directory_name("/tmp/myrepo.git", Some("custom".into())),
            Some("custom".to_string())
        );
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

    #[test]
    fn title_duplicate_and_similarity() {
        let tries = vec![
            Trial { basename: "2026-12-01-inxeoz-bash-ai".into(), path: "/w/2026-12-01-inxeoz-bash-ai".into(), is_symlink: false, mtime: 1.0, base_score: 2.0 },
            Trial { basename: "2026-12-21-inxeoz-bash-ai".into(), path: "/w/2026-12-21-inxeoz-bash-ai".into(), is_symlink: false, mtime: 2.0, base_score: 3.0 },
        ];
        assert!(has_exact_title(&tries, "inxeoz-bash-ai"));
        assert!(has_exact_title(&tries, "2026-12-01-inxeoz-bash-ai") == false);
        assert!(!has_exact_title(&tries, "inxeoz-bash"));
        let (score, best) = best_title_match(&tries, "inxeoz-bash-ai").unwrap();
        assert!(score > 0.0);
        assert_eq!(best.path, "/w/2026-12-01-inxeoz-bash-ai");
        let ranked = rank_tries(&tries, "inxeoz-bash-ai", 10);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].1.path, "/w/2026-12-21-inxeoz-bash-ai");
        assert!(ranked[0].0.score > ranked[1].0.score);
    }
}
