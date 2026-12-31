//! POSIX shell script emission shared by bash/zsh/fish and Nushell wrappers.

use std::path::Path;

pub const SCRIPT_WARNING: &str =
    "# if you can read this, you didn't launch try from an alias. run try --help.";

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn script_text(cmds: &[String]) -> String {
    let mut out = String::new();
    for (i, cmd) in cmds.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        out.push_str(cmd);
        if i + 1 < cmds.len() {
            out.push_str(" && \\\n");
        } else {
            out.push('\n');
        }
    }
    out
}

pub fn emit_script(cmds: &[String]) {
    println!("{}", SCRIPT_WARNING);
    print!("{}", script_text(cmds));
}

pub fn script_target_dir(cmds: &[String]) -> Option<String> {
    let last = cmds.iter().rev().find(|c| c.starts_with("cd "))?;
    let raw = last
        .trim_start_matches("cd ")
        .split(" 2>/dev/null")
        .next()?
        .trim();
    if raw.len() < 2 || !raw.starts_with('\'') || !raw.ends_with('\'') {
        return None;
    }
    Some(raw[1..raw.len() - 1].replace("'\\''", "'"))
}

pub fn terminal_rename_commands(path: &str) -> Vec<String> {
    let name = std::path::Path::new(path)
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let stripped = name
        .strip_prefix(|c: char| c.is_ascii_digit())
        .unwrap_or(&name);
    // Strip YYYY-MM-DD- prefix when present
    let label_name = if name.len() > 11
        && name.as_bytes()[4] == b'-'
        && name.as_bytes()[7] == b'-'
        && name.as_bytes()[10] == b'-'
        && name[..10].bytes().all(|b| b.is_ascii_digit() || b == b'-')
    {
        &name[11..]
    } else {
        stripped
    };
    let label = format!("try: {}", label_name);
    let herdr_env = std::env::var("HERDR_ENV").unwrap_or_default();
    let herdr_pane = std::env::var("HERDR_PANE_ID").unwrap_or_default();
    let herdr_ws = std::env::var("HERDR_WORKSPACE_ID").unwrap_or_default();
    let cmux_socket = std::env::var("CMUX_SOCKET_PATH").unwrap_or_default();
    let cmux_bundle = std::env::var("CMUX_BUNDLE_ID").unwrap_or_default();

    if herdr_env == "1" && !herdr_pane.is_empty() {
        let mut cmds = vec![format!(
            "command -v herdr >/dev/null 2>&1 && herdr pane report-metadata {} --source try --title {} >/dev/null 2>&1 || true",
            shell_quote(&herdr_pane),
            shell_quote(&label)
        )];
        if herdr_pane.ends_with(":p1") && !herdr_ws.is_empty() {
            cmds.push(format!(
                "command -v herdr >/dev/null 2>&1 && herdr workspace rename {} {} >/dev/null 2>&1 || true",
                shell_quote(&herdr_ws),
                shell_quote(&label)
            ));
        }
        cmds
    } else if !cmux_socket.is_empty() || !cmux_bundle.is_empty() {
        vec![format!(
            "command -v cmux >/dev/null 2>&1 && cmux rename-tab {} >/dev/null 2>&1 || true",
            shell_quote(&label)
        )]
    } else {
        Vec::new()
    }
}

pub fn script_cd(path: &str) -> Vec<String> {
    let mut cmds = vec![
        format!("touch {}", shell_quote(path)),
        format!("echo {}", shell_quote(path)),
        format!("cd {}", shell_quote(path)),
    ];
    cmds.extend(terminal_rename_commands(path));
    cmds
}

pub fn script_mkdir_cd(path: &str) -> Vec<String> {
    let mut cmds = vec![format!("mkdir -p {}", shell_quote(path))];
    cmds.extend(script_cd(path));
    cmds
}

pub fn script_clone(path: &str, uri: &str) -> Vec<String> {
    let source = crate::dirs::clone_source(uri);
    let flags = crate::dirs::clone_depth_flags(uri);
    let mut cmds = vec![
        format!("mkdir -p {}", shell_quote(path)),
        format!("echo {}", shell_quote(&format!("Using git clone to create this trial from {}.", uri))),
        format!("git clone {} {} {}", flags, shell_quote(&source), shell_quote(path)),
    ];
    cmds.extend(script_cd(path));
    cmds
}

pub fn script_clone_pr(path: &str, uri: &str, pr_id: &str) -> Vec<String> {
    let refspec = format!("pull/{}/head", pr_id);
    let mut cmds = vec![
        format!("mkdir -p {}", shell_quote(path)),
        format!("echo {}", shell_quote(&format!("Using git clone to create this trial from {} PR #{}.", uri, pr_id))),
        format!("git clone --depth 1 {} {}", shell_quote(uri), shell_quote(path)),
        format!("git -C {} fetch --depth 1 origin {}", shell_quote(path), shell_quote(&refspec)),
        format!("git -C {} checkout --detach FETCH_HEAD", shell_quote(path)),
    ];
    cmds.extend(script_cd(path));
    cmds
}

pub fn script_worktree(path: &str, repo: Option<&str>) -> Vec<String> {
    let r = repo.map(shell_quote);
    let worktree_cmd = match &r {
        Some(r) => format!(
            "/usr/bin/env sh -c 'if git -C {} rev-parse --is-inside-work-tree >/dev/null 2>&1; then repo=$(git -C {} rev-parse --show-toplevel); git -C \"$repo\" worktree add --detach {} >/dev/null 2>&1 || true; fi; exit 0'",
            r, r, shell_quote(path)
        ),
        None => format!(
            "/usr/bin/env sh -c 'if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then repo=$(git rev-parse --show-toplevel); git -C \"$repo\" worktree add --detach {} >/dev/null 2>&1 || true; fi; exit 0'",
            shell_quote(path)
        ),
    };
    let src = repo.unwrap_or(".");
    let mut cmds = vec![
        format!("mkdir -p {}", shell_quote(path)),
        format!("echo {}", shell_quote(&format!("Using git worktree to create this trial from {}.", src))),
        worktree_cmd,
    ];
    cmds.extend(script_cd(path));
    cmds
}

pub fn script_delete(items: &[(String, String)], base_path: &str) -> Vec<String> {
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| base_path.to_string());
    let mut cmds = vec![format!("cd {}", shell_quote(base_path))];
    for (_, basename) in items {
        cmds.push(format!(
            "test -d {} && rm -rf {}",
            shell_quote(basename),
            shell_quote(basename)
        ));
        cmds.push(format!("echo {}", shell_quote(&format!("folder delete {}", basename))));
    }
    let fallback = if cwd == base_path {
        Path::new(base_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| base_path.to_string())
    } else {
        base_path.to_string()
    };
    cmds.push(format!("cd {} 2>/dev/null || cd {}", shell_quote(&cwd), shell_quote(&fallback)));
    cmds
}

pub fn script_ascend(source: &str, dest: &str, basename: &str, base_path: &str) -> Vec<String> {
    let symlink_path = std::path::Path::new(base_path).join(basename);
    let git_file = std::path::Path::new(source).join(".git");
    let mut cmds = Vec::new();
    if git_file.is_file() {
        cmds.push(format!(
            "git worktree move {} {}",
            shell_quote(source),
            shell_quote(dest)
        ));
    } else {
        cmds.push(format!("mv {} {}", shell_quote(source), shell_quote(dest)));
    }
    cmds.push(format!(
        "ln -s {} {}",
        shell_quote(dest),
        shell_quote(&symlink_path.to_string_lossy())
    ));
    cmds.push(format!("echo {}", shell_quote(&format!("Graduated: {} → {}", basename, dest))));
    cmds.extend(script_cd(dest));
    cmds
}

pub fn script_rename(base_path: &str, old_name: &str, new_name: &str) -> Vec<String> {
    let new_path = std::path::Path::new(base_path).join(new_name);
    let mut cmds = vec![
        format!("cd {}", shell_quote(base_path)),
        format!("mv {} {}", shell_quote(old_name), shell_quote(new_name)),
        format!("echo {}", shell_quote(&new_path.to_string_lossy())),
        format!("cd {}", shell_quote(&new_path.to_string_lossy())),
    ];
    cmds.extend(terminal_rename_commands(&new_path.to_string_lossy()));
    cmds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_dir_handles_quotes() {
        let path = r#"/tmp/2025-01-01-it's "quoted""#;
        let cmds = script_cd(path);
        assert_eq!(script_target_dir(&cmds), Some(path.to_string()));
    }

    #[test]
    fn script_text_chains_with_indent() {
        let text = script_text(&["a".into(), "b".into()]);
        assert_eq!(text, "a && \\\n  b\n");
    }

    #[test]
    fn script_clone_uses_depth_one() {
        let cmds = script_clone("/tmp/tries/2026-12-24-u-r", "https://dev.azure.com/o/p/_git/r");
        assert_eq!(cmds[2], "git clone --depth 1 'https://dev.azure.com/o/p/_git/r' '/tmp/tries/2026-12-24-u-r'");
    }

    #[test]
    fn script_clone_local_uses_no_local() {
        let cmds = script_clone("/tmp/tries/2026-12-24-r", "/tmp/repo");
        assert_eq!(cmds[2], "git clone --depth 1 --no-local '/tmp/repo' '/tmp/tries/2026-12-24-r'");
    }

    #[test]
    fn script_clone_pr_uses_depth_one() {
        let cmds = script_clone_pr("/tmp/tries/2026-12-24-u-r", "https://github.com/u/r.git", "124");
        assert_eq!(cmds[2], "git clone --depth 1 'https://github.com/u/r.git' '/tmp/tries/2026-12-24-u-r'");
        assert_eq!(cmds[3], "git -C '/tmp/tries/2026-12-24-u-r' fetch --depth 1 origin 'pull/124/head'");
    }
}
