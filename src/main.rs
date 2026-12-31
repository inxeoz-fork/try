//! try-rs: ephemeral workspace manager with a ratatui terminal interface.

mod dirs;
mod fuzzy;
mod script;
mod shell;
mod tui;

use std::io::Write;
use std::path::Path;

use script::{
    emit_script, script_ascend, script_clone, script_clone_pr, script_delete,
    script_mkdir_cd, script_rename, script_target_dir, script_text, script_worktree,
    script_cd,
};
use shell::{default_command_name, detect_shell, init_snippet, json_string, rc_file};
use tui::{parse_key_tokens, Selector, SelectorOptions, Action};

const VERSION: &str = "1.10.1";
const DEFAULT_TRIES_PATH: &str = "~/Work";

fn print_global_help() {
    eprint!(r#"try v{VERSION} - ephemeral workspace manager

To use try, add to your shell config:

  # bash/zsh (~/.bashrc or ~/.zshrc)
  eval "$(trycd init ~/Work)"

  # fish (~/.config/fish/config.fish)
  eval (trycd init ~/Work | string collect)

  # nushell (~/.config/nushell/config.nu)
  trycd init | save -f ~/.config/nushell/try.nu
  # then in config.nu: source ~/.config/nushell/try.nu

  # keyword-safe name for any shell (nushell, powershell)
  eval "$(trycd init --name trycd)"

Usage:
  trycd [query]         Interactive directory selector
  trycd clone <url>     Clone repo into dated directory
  trycd worktree <name> Create worktree from current git repo
  trycd --help          Show this help

Commands:
  init [path]           Output shell function definition (--name NAME, --shell SHELL)
  install [path]        Add shell integration to shell config
  clone <url> [name]    Clone git repo into date-prefixed directory
  worktree <name>       Create worktree in dated directory

Examples:
  trycd                 Open interactive selector
  trycd project         Selector with initial filter
  trycd clone https://github.com/user/repo
  trycd https://github.com/user/repo/pull/123
  trycd worktree feature-branch

Manual mode (without alias):
  trycd exec [query]    Output shell script to eval
  trycd exec --format json [query]   Output JSON for custom wrappers

Environment:
  TRY_PATH          Tries directory (default: ~/Work)
  TRY_PROJECTS      Graduate destination (default: parent of TRY_PATH)

Keyboard:
  ↑/↓, Ctrl-P/N     Navigate
  Enter              Select / Create new
  Ctrl-R             Rename
  Ctrl-G             Graduate
  Ctrl-D             Mark for deletion
  Ctrl-T             Create new try
  Esc                Cancel
"#);
}

fn extract_option_with_value(args: &mut Vec<String>, opt: &str) -> Option<String> {
    let mut found = None;
    let mut i = args.len();
    while i > 0 {
        i -= 1;
        let a = &args[i];
        if a == opt || a.starts_with(&format!("{}=", opt)) {
            found = Some(i);
            break;
        }
    }
    let idx = found?;
    let arg = args.remove(idx);
    if let Some((_, val)) = arg.split_once('=') {
        Some(val.to_string())
    } else {
        if idx < args.len() { Some(args.remove(idx)) } else { None }
    }
}

fn expand_path(p: &str) -> String {
    if p == "~" || p.starts_with("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return p.replacen('~', &home, 1);
    }
    if p.starts_with('/') { return p.to_string(); }
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Path::new(&cwd).join(p).to_string_lossy().into_owned()
}

fn emit_output(cmds: &[String], format: Option<&str>) {
    if format == Some("json") {
        let dir = script_target_dir(cmds)
            .map(|s| json_string(&s))
            .unwrap_or_else(|| "null".to_string());
        let is_delete = cmds.iter().any(|c| c.contains("rm -rf"));
        println!("{{\"ok\":true,\"dir\":{},\"delete\":{},\"script\":{}}}",
            dir, is_delete, json_string(&script_text(cmds)));
    } else {
        emit_script(cmds);
    }
}

fn emit_cancelled(format: Option<&str>) -> ! {
    if format == Some("json") {
        println!("{{\"ok\":false,\"message\":\"Cancelled.\"}}");
        std::process::exit(0);
    } else {
        println!("Cancelled.");
        std::process::exit(1);
    }
}

fn cmd_clone(args: &[String], tries_path: &str) -> Vec<String> {
    let uri = match args.first() {
        Some(u) => u.as_str(),
        None => {
            eprintln!("Error: git URI required for clone command");
            eprintln!("Usage: try clone <git-uri> [name]");
            std::process::exit(1);
        }
    };
    let custom = args.get(1).map(|s| s.as_str());
    let dir_name = match dirs::generate_clone_directory_name(uri, custom) {
        Some(n) => n,
        None => {
            eprintln!("Error: Unable to parse git URI: {}", uri);
            std::process::exit(1);
        }
    };
    let path = Path::new(tries_path).join(dir_name).to_string_lossy().into_owned();
    if let Some(pr) = dirs::github_pr_details(uri) {
        script_clone_pr(&path, &pr.git_uri, &pr.pr_id)
    } else {
        script_clone(&path, uri)
    }
}

fn cmd_cd(
    args: &[String],
    tries_path: &str,
    and_type: Option<String>,
    and_exit: bool,
    and_keys: Option<String>,
    and_confirm: Option<String>,
) -> Option<Vec<String>> {
    if args.first().map(|s| s.as_str()) == Some("clone") {
        return Some(cmd_clone(&args[1..], tries_path));
    }
    if let Some(first) = args.first() {
        if first.starts_with('.') {
            let path_arg = first.as_str();
            let custom = args[1..].join(" ");
            let repo_dir = expand_path(path_arg);
            if path_arg == "." && custom.trim().is_empty() {
                eprintln!("Error: 'try .' requires a name argument");
                eprintln!("Usage: try . <name>");
                std::process::exit(1);
            }
            let base = if !custom.trim().is_empty() {
                custom.split_whitespace().collect::<Vec<_>>().join("-")
            } else {
                Path::new(&repo_dir).file_name().unwrap_or_default().to_string_lossy().into_owned()
            };
            let date = dirs::now_date_prefix();
            let base = dirs::resolve_unique_name_with_versioning(tries_path, &date, &base);
            let full = Path::new(tries_path).join(format!("{}-{}", date, base)).to_string_lossy().into_owned();
            if Path::new(&repo_dir).join(".git").exists() {
                return Some(script_worktree(&full, Some(&repo_dir)));
            } else {
                return Some(script_mkdir_cd(&full));
            }
        }
    }
    let search_term = args.join(" ");
    let first_word = search_term.split_whitespace().next().unwrap_or("");
    if dirs::is_git_uri(first_word) {
        let mut parts = search_term.splitn(2, char::is_whitespace);
        let uri = parts.next().unwrap_or("").to_string();
        let custom = parts.next().map(|s| s.trim().to_string());
        let dir_name = match dirs::generate_clone_directory_name(&uri, custom.as_deref()) {
            Some(n) => n,
            None => {
                eprintln!("Error: Unable to parse git URI: {}", uri);
                std::process::exit(1);
            }
        };
        let path = Path::new(tries_path).join(dir_name).to_string_lossy().into_owned();
        return Some(if let Some(pr) = dirs::github_pr_details(&uri) {
            script_clone_pr(&path, &pr.git_uri, &pr.pr_id)
        } else {
            script_clone(&path, &uri)
        });
    }

    let keys = and_keys.as_deref().map(parse_key_tokens);
    let test_no_cls = and_exit || keys.as_ref().map(|k| !k.is_empty()).unwrap_or(false);
    let (width, height) = tui::terminal_size(None, None);
    let mut opts = SelectorOptions {
        base_path: tries_path.to_string(),
        initial_input: and_type,
        search_term,
        test_render_once: and_exit,
        test_no_cls,
        test_keys: keys,
        test_confirm: and_confirm,
        width,
        height,
        try_projects: std::env::var("TRY_PROJECTS").ok().filter(|s| !s.is_empty()),
        interactive: false,
    };
    let interactive = !test_no_cls && is_tty(0) && is_tty(2);
    opts.interactive = interactive;
    let mut selector = Selector::new(opts);
    if interactive { tui::enable_raw_mode(); }
    let action = selector.run();
    if interactive { tui::disable_raw_mode(); }
    let result = match action {
        Action::Cd { path } => script_cd(&path),
        Action::Mkdir { path } => script_mkdir_cd(&path),
        Action::Delete { paths, base_path } => script_delete(&paths, &base_path),
        Action::Rename { base_path, old, new } => script_rename(&base_path, &old, &new),
        Action::Ascend { source, dest, basename, base_path } =>
            script_ascend(&source, &dest, &basename, &base_path),
        Action::Cancel => return None,
    };
    Some(result)
}

fn is_tty(fd: i32) -> bool {
    extern "C" { fn isatty(fd: i32) -> i32; }
    unsafe { isatty(fd) == 1 }
}

fn cmd_init(args: &[String], tries_path: Option<&str>) {
    let mut rest = args.to_vec();
    let explicit_path = if rest.first().map(|s| s.starts_with('/')).unwrap_or(false) {
        Some(expand_path(&rest.remove(0)))
    } else { None };
    let name = extract_option_with_value(&mut rest, "--name");
    let shell_opt = extract_option_with_value(&mut rest, "--shell");
    let default_path = tries_path
        .map(|s| s.to_string())
        .unwrap_or_else(|| expand_path(DEFAULT_TRIES_PATH));
    let shell = match shell_opt.as_deref() {
        Some(s) if matches!(s, "nu" | "bash" | "zsh" | "fish" | "pwsh") => s.to_string(),
        Some(s) => { eprintln!("Error: unknown shell '{}'", s); std::process::exit(1); }
        None => detect_shell().unwrap_or("bash").to_string(),
    };
    let name = name.unwrap_or_else(|| default_command_name(&shell).to_string());
    let bin = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "trycd".into());
    match init_snippet(&shell, &bin, explicit_path.as_deref(), &default_path, &name) {
        Ok(s) => print!("{}", s),
        Err(e) => { eprintln!("{}", e); std::process::exit(1); }
    }
}

fn cmd_install(args: &[String], tries_path: Option<&str>) {
    let mut rest = args.to_vec();
    let explicit_path = if rest.first().map(|s| s.starts_with('/')).unwrap_or(false) {
        Some(expand_path(&rest.remove(0)))
    } else { None };
    let name = extract_option_with_value(&mut rest, "--name");
    let shell_opt = extract_option_with_value(&mut rest, "--shell");
    let default_path = tries_path
        .map(|s| s.to_string())
        .unwrap_or_else(|| expand_path(DEFAULT_TRIES_PATH));
    let detected = match shell_opt.as_deref() {
        Some(s) if matches!(s, "nu" | "bash" | "zsh" | "fish" | "pwsh") => s.to_string(),
        Some(s) => { eprintln!("Error: unknown shell '{}'", s); std::process::exit(1); }
        None => match detect_shell() {
            Some(s) => s.to_string(),
            None => {
                eprintln!("Error: could not determine shell config file");
                eprintln!("Your shell was detected as: unknown");
                eprintln!("Run 'try init' and manually add the output to your shell config.");
                std::process::exit(1);
            }
        },
    };
    let shell: &str = &detected;
    let name = name.unwrap_or_else(|| default_command_name(&shell).to_string());
    let rc = match rc_file(shell) {
        Some(r) => expand_path(&r),
        None => {
            eprintln!("Error: could not determine shell config file");
            eprintln!("Your shell was detected as: {}", shell);
            eprintln!("Run 'try init' and manually add the output to your shell config.");
            std::process::exit(1);
        }
    };
    let bin = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "trycd".into());
    let snippet = match init_snippet(shell, &bin, explicit_path.as_deref(), &default_path, &name) {
        Ok(s) => s,
        Err(e) => { eprintln!("{}", e); std::process::exit(1); }
    };
    if Path::new(&rc).exists() && std::fs::read_to_string(&rc).unwrap_or_default().contains("# try shell integration") {
        eprintln!("try is already installed in {}", rc);
        eprintln!("To reinstall, remove the '# try shell integration' block first.");
        std::process::exit(0);
    }
    if Path::new(&rc).exists() && std::fs::OpenOptions::new().append(true).open(&rc).is_err() {
        eprintln!("Warning: {} is read-only, skipping.", rc);
        eprintln!("Run 'try init' and manually add the output to your shell config.");
        std::process::exit(1);
    }
    if let Some(parent) = Path::new(&rc).parent() { std::fs::create_dir_all(parent).ok(); }
    let mut f = match std::fs::OpenOptions::new().create(true).append(true).open(&rc) {
        Ok(f) => f,
        Err(_) => {
            eprintln!("Warning: {} is read-only, skipping.", rc);
            eprintln!("Run 'try init' and manually add the output to your shell config.");
            std::process::exit(1);
        }
    };
    let _ = write!(f, "\n# try shell integration\n{}", snippet);
    eprintln!("Added try shell integration to {}", rc);
    if shell == "pwsh" {
        eprintln!("Restart your shell or run: . $PROFILE");
    } else {
        eprintln!("Restart your shell or run: source {}", rc);
    }
}

fn cmd_worktree(args: &[String], tries_path: &str) -> Vec<String> {
    let mut rest = args.to_vec();
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let repo = if rest.first().map(|s| s.as_str()) == Some("dir") {
        let _ = rest.remove(0);
        None
    } else {
        rest.first().cloned().map(|r| expand_path(&r))
    };
    let repo_dir = repo.clone().unwrap_or_else(|| cwd.clone());
    let custom_name = if repo.is_some() && !rest.is_empty() {
        let _ = rest.remove(0);
        Some(rest.join(" "))
    } else {
        let joined = rest.join(" ");
        if joined.is_empty() { None } else { Some(joined) }
    };
    let full = dirs::worktree_path(tries_path, &repo_dir, custom_name.as_deref());
    let explicit_repo = if repo_dir != cwd { Some(repo_dir) } else { None };
    script_worktree(&full, explicit_repo.as_deref())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--no-colors" || a == "--no-expand-tokens") {
        tui::set_colors_enabled(false);
    }
    if std::env::var("NO_COLOR").map(|s| !s.is_empty()).unwrap_or(false) {
        tui::set_colors_enabled(false);
    }
    args.retain(|a| a != "--no-colors" && a != "--no-expand-tokens");

    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_global_help();
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-v") {
        eprintln!("try {}", VERSION);
        return;
    }

    let path_opt = extract_option_with_value(&mut args, "--path");
    let and_type = extract_option_with_value(&mut args, "--and-type");
    let and_exit = args.iter().any(|a| a == "--and-exit");
    args.retain(|a| a != "--and-exit");
    let and_keys = extract_option_with_value(&mut args, "--and-keys");
    let and_confirm = extract_option_with_value(&mut args, "--and-confirm");
    let format = extract_option_with_value(&mut args, "--format");

    let command = if args.is_empty() { None } else { Some(args.remove(0)) };
    let tries_path = path_opt.as_ref()
        .map(|p| expand_path(p))
        .unwrap_or_else(|| expand_path(&std::env::var("TRY_PATH").unwrap_or_else(|_| DEFAULT_TRIES_PATH.into())));

    let mut rest = args.clone();
    if let Some(ref cmd) = command {
        rest.insert(0, cmd.clone());
    }
    let output = match command.as_deref() {
        None => { print_global_help(); std::process::exit(2); }
        Some("init") => { cmd_init(&args, path_opt.as_deref()); return; }
        Some("install") => { cmd_install(&args, path_opt.as_deref()); return; }
        Some("clone") => cmd_clone(&args, &tries_path),
        Some("worktree") => cmd_worktree(&args, &tries_path),
        Some("exec") => match args.first().map(|s| s.as_str()) {
            Some("clone") => cmd_clone(&args[1..], &tries_path),
            Some("worktree") => cmd_worktree(&args[1..], &tries_path),
            Some("cd") => match cmd_cd(&args[1..], &tries_path, and_type, and_exit, and_keys, and_confirm) {
                Some(s) => s,
                None => emit_cancelled(format.as_deref()),
            },
            _ => match cmd_cd(&args, &tries_path, and_type, and_exit, and_keys, and_confirm) {
                Some(s) => s,
                None => emit_cancelled(format.as_deref()),
            },
        },
        Some(_) => match cmd_cd(&rest, &tries_path, and_type, and_exit, and_keys, and_confirm) {
            Some(s) => s,
            None => emit_cancelled(format.as_deref()),
        },
    };
    emit_output(&output, format.as_deref());
}
