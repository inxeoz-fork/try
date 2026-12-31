//! Shell integration snippets and shell detection.

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

pub fn json_string(s: &str) -> String {
    format!("\"{}\"", json_escape(s))
}

pub fn detect_shell() -> Option<&'static str> {
    let shell_env = std::env::var("SHELL").unwrap_or_default();
    if shell_env.contains("fish") { return Some("fish"); }
    if shell_env.contains("zsh") { return Some("zsh"); }
    if shell_env.contains("bash") { return Some("bash"); }
    if is_nu_name(&shell_env) { return Some("nu"); }
    if std::env::var_os("PSModulePath").is_some() { return Some("pwsh"); }

    let parent = parent_process_name();
    if parent.contains("fish") { return Some("fish"); }
    if parent.contains("zsh") { return Some("zsh"); }
    if parent.contains("bash") { return Some("bash"); }
    if is_nu_name(&parent) { return Some("nu"); }
    if parent.to_lowercase().contains("pwsh") || parent.to_lowercase().contains("powershell") {
        return Some("pwsh");
    }
    None
}

fn is_nu_name(value: &str) -> bool {
    matches!(value.rsplit('/').next().map(str::trim), Some("nu") | Some("nushell"))
}

fn parent_process_name() -> String {
    let ppid = unsafe { libc_getppid() };
    #[cfg(target_os = "linux")]
    {
        if let Ok(s) = std::fs::read_to_string(format!("/proc/{}/comm", ppid)) {
            return s.trim().to_string();
        }
    }
    let out = std::process::Command::new("ps")
        .args(["c", "-p", &ppid.to_string(), "-o", "ucomm="])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}

#[cfg(target_os = "linux")]
unsafe fn libc_getppid() -> i32 {
    extern "C" { fn getppid() -> i32; }
    getppid()
}

#[cfg(not(target_os = "linux"))]
unsafe fn libc_getppid() -> i32 {
    let out = std::process::Command::new("ps")
        .args(["-p", "$$", "-o", "ppid="])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or(1),
        Err(_) => 1,
    }
}

pub fn default_command_name(shell: &str) -> &'static str {
    match shell {
        "nu" | "pwsh" => "trycd",
        _ => "try",
    }
}

pub fn rc_file(shell: &str) -> Option<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    match shell {
        "nu" => Some(format!("{}/.config/nushell/config.nu", home)),
        "fish" => Some(format!("{}/.config/fish/config.fish", home)),
        "zsh" => Some(format!("{}/.zshrc", home)),
        "bash" => {
            let rc = format!("{}/.bashrc", home);
            if std::path::Path::new(&rc).exists() {
                Some(rc)
            } else {
                Some(format!("{}/.bash_profile", home))
            }
        }
        "pwsh" => std::env::var("PROFILE").ok().or_else(|| {
            #[cfg(windows)]
            {
                let user = std::env::var("USERPROFILE").unwrap_or(home.clone());
                Some(format!("{}/Documents/PowerShell/Microsoft.PowerShell_profile.ps1", user))
            }
            #[cfg(not(windows))]
            {
                Some(format!("{}/.config/powershell/Microsoft.PowerShell_profile.ps1", home))
            }
        }),
        _ => None,
    }
}

pub fn valid_command_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub fn init_snippet(
    shell: &str,
    bin_path: &str,
    explicit_path: Option<&str>,
    default_path: &str,
    name: &str,
) -> Result<String, String> {
    if !valid_command_name(name) {
        return Err(format!("Error: invalid command name '{}'", name));
    }
    let quoted_bin = shell_quote(bin_path);
    let snippet = match shell {
        "nu" => {
            if name == "try" {
                return Err("Error: 'try' is a Nushell keyword; use --name trycd (or another name).".into());
            }
            let safe_root = match explicit_path {
                Some(p) => shell_quote(p),
                None => "(if ('TRY_PATH' in $env) { $env.TRY_PATH } else { ".to_string()
                    + &shell_quote(default_path)
                    + " })",
            };
            let path_arg = match explicit_path {
                Some(p) => format!(" --path {}", shell_quote(p)),
                None => format!(
                    " --path (if ('TRY_PATH' in $env) {{ $env.TRY_PATH }} else {{ {} }})",
                    shell_quote(default_path)
                ),
            };
            format!(
                "def --env {name} [
  ...args: string
  --and-keys: string
  --and-type: string
  --and-confirm: string
  --and-exit
] {{
  let extra = (
    (if $and_keys != null {{ ['--and-keys' $and_keys] }} else {{ [] }})
    ++ (if $and_type != null {{ ['--and-type' $and_type] }} else {{ [] }})
    ++ (if $and_confirm != null {{ ['--and-confirm' $and_confirm] }} else {{ [] }})
    ++ (if $and_exit {{ ['--and-exit'] }} else {{ [] }})
  )
  let res = (^{quoted_bin} exec{path_arg} ...$extra ...$args --format json | from json)
  if $res.ok {{
    if ($res.delete? == true) {{
      cd {safe_root}
    }} else if ($res.dir != null and ($res.dir | path exists)) {{
      cd $res.dir
    }}
    ^sh -c $res.script
    if ($res.dir != null and ($res.dir | path exists)) {{
      cd $res.dir
    }}
  }} else {{
    print $res.message
  }}
}}
"
            )
        }
        "fish" => {
            let path_arg = match explicit_path {
                Some(p) => format!(" --path {}", shell_quote(p)),
                None => format!(
                    " --path (if set -q TRY_PATH; echo \"$TRY_PATH\"; else; echo {}; end)",
                    shell_quote(default_path)
                ),
            };
            format!(
                "function {name}
  set -l out ({quoted_bin} exec{path_arg} $argv 2>/dev/tty | string collect)
  if test $pipestatus[1] -eq 0
    eval $out
  else
    echo $out
  end
end
"
            )
        }
        "pwsh" => {
            let path_expr = match explicit_path {
                Some(p) => shell_quote(p),
                None => format!("$(if ($env:TRY_PATH) {{ $env:TRY_PATH }} else {{ {} }})", shell_quote(default_path)),
            };
            format!(
                "function {name} {{
  $tryPath = {path_expr}
  $tempErr = [System.IO.Path]::GetTempFileName()
  $out = & {quoted_bin} exec --path $tryPath @args 2>$tempErr
  if ($LASTEXITCODE -eq 0) {{
    $out | Invoke-Expression
  }} else {{
    Get-Content $tempErr | Write-Host
    $out | Write-Output
  }}
  Remove-Item $tempErr -ErrorAction SilentlyContinue
}}
"
            )
        }
        _ => {
            let path_arg = match explicit_path {
                Some(p) => format!(" --path {}", shell_quote(p)),
                None => format!(" --path \"${{TRY_PATH:-{}}}\"", default_path),
            };
            format!(
                "{name}() {{
  local out
  out=$({quoted_bin} exec{path_arg} \"$@\" 2>/dev/tty)
  if [ $? -eq 0 ]; then
    eval \"$out\"
  else
    echo \"$out\"
  fi
}}
"
            )
        }
    };
    Ok(snippet)
}
