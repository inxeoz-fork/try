# `try` CLI Contract Specification

Source of truth: `try.rb` lines 1010–1822 (plus `TryCompat` lines 11–91 and
`TrySelector::TRY_PATH` / `TRY_PROJECTS` lines 105–106) and the spec tests listed
below. Version in this source: `VERSION = "1.10.1"`.
Supporting docs: `spec/command_line.md`, `spec/init_spec.md`.

All help, version, error, install-status, and `Cancelled.` messages go to **stderr**.
Shell scripts and JSON go to **stdout**. The TUI renders to **stderr**.

---

## 1. Entry point and global option parsing

Entry guard: `if $0 == __FILE__ || TryCompat.compiled_binary?`, where
`compiled_binary?` is `!File.basename($0).end_with?(".rb")`.

Processing order on `ARGV` (mutated in place):

1. **Early color flags**
   - `ARGV.delete('--no-colors')`, then `disable_colors ||= ARGV.delete('--no-expand-tokens')`
     (short-circuit: when `--no-colors` is present, `--no-expand-tokens` stays in `ARGV`).
   - `Tui.disable_colors!` if either flag was found, or if `ENV['NO_COLOR']` is non-empty.
2. **Global help** — if `ARGV` contains `--help` or `-h` **anywhere**, print
   `print_global_help` to stderr and `exit 0`. Help text starts with
   `try v<VERSION> - ephemeral workspace manager` and contains `Usage:`,
   `Commands:`, `Examples:`, `Manual mode (without alias):`, `Environment:`, `Keyboard:`.
3. **Version** — if `ARGV` contains `--version` or `-v` **anywhere**, print
   `try <VERSION>` (`try 1.10.1`) to stderr and `exit 0`.
4. **Value options extracted from anywhere in `ARGV`** via
   `extract_option_with_value!(args, opt_name)` — scans **from the end**, so the
   **last occurrence wins**; removes both `--opt=VALUE` and `--opt VALUE`
   (space-separated):
   - `--path`: `tries_path = File.expand_path(extract_option_with_value!(ARGV, '--path') || TrySelector::TRY_PATH)`
     where `TrySelector::TRY_PATH = ENV['TRY_PATH'] || File.expand_path("~/src/tries")`.
   - Undocumented test flags (also extracted before command shift): `--and-type`,
     `--and-exit`, `--and-keys`, `--and-confirm`, `--format`.
5. `command = ARGV.shift` — the first remaining token is the command; remaining
   `ARGV` are its positional arguments. There is no `OptionParser` subcommand
   object; unknown flags are not rejected and fall through as query/args.

`--no-expand-tokens` is an alias for `--no-colors`; `NO_COLOR` (any non-empty
value) also disables colors.

### Global option table

| Option | Scope | Effect |
|---|---|---|
| `--help`, `-h` | anywhere | Help to stderr, exit 0 (takes precedence over `--version`) |
| `--version`, `-v` | anywhere | `try X.Y.Z` to stderr, exit 0 |
| `--path PATH`, `--path=PATH` | anywhere (last wins) | Override tries root; expanded with `File.expand_path`. Both forms accepted with spaces in path |
| `--no-colors` | anywhere | Disable ANSI styling (`Tui.disable_colors!`) |
| `--no-expand-tokens` | anywhere | Same as `--no-colors` |
| `--format json` | exec/any command | Structured JSON output instead of shell script |
| `--and-keys`, `--and-type`, `--and-exit`, `--and-confirm` | undocumented test hooks | Drive TUI non-interactively |

---

## 2. Command routing

| `command` | Behavior | Exit |
|---|---|---|
| `nil` (no args after options) | `print_global_help` (stderr) | 2 |
| `clone` | `emit_output(cmd_clone!(ARGV, tries_path), output_format)` | 0 (or 1 on `cmd_clone!` error) |
| `init` | `cmd_init!(ARGV, tries_path)` (prints snippet, exits internally) | 0 (or 1 on bad name) |
| `install` | `cmd_install!(ARGV, tries_path)` (edits rc file, exits internally) | 0 or 1 |
| `exec` | Dispatch on `ARGV.first` as subcommand: `clone`, `worktree`, `cd`, or default selector | 0 on script, `emit_cancelled` on nil |
| `worktree` | Same worktree logic as `exec worktree` | 0 |
| anything else | `cmd_cd!(ARGV.unshift(command), ...)`: treated as query / shortcut | 0 on script, `emit_cancelled` on nil |

`exec` subcommand details:
- `exec clone [uri] [name]` → `cmd_clone!`, `emit_output`.
- `exec worktree [repo|dir] [name...]` → see §5.3.
- `exec cd [args...]` → `cmd_cd!`; if result array is non-nil → `emit_output` and
  `exit 0`; else `emit_cancelled(output_format)`.
- `exec` with no subcommand or any other first token → same as `exec cd` with
  all args passed to `cmd_cd!`.

`emit_output` and the `clone`/`worktree` branches fall off the end of the script
with implicit exit 0.

---

## 3. URI parsing, naming, and collision versioning

### `parse_git_uri(uri)` (Rust; returns `Option<GitUri { user, repo }>`)
Handles any Git source; directory names use `<user>-<repo>` when a user/project
segment exists, otherwise just `<repo>`:
1. `file:` URIs (`file:///path`, `file://localhost/path`, `file:/path`) → local repo name
2. `<scheme>://[user@]host/path` (http, https, ssh, git, ...) → last path segment
   as repo, first segment as user; Azure DevOps (`dev.azure.com`, `ssh.dev.azure.com`,
   `*.visualstudio.com`) uses the project segment (`/_git/<repo>` or `/v3/org/project/repo`)
3. SCP-style `[user@]host:path` → last segment as repo, `user@` prefix (unless `git`)
   or first path segment as user; Azure SSH `/v3/org/project/repo` uses `project`
4. Plain local path (`/abs`, `./rel`, `../rel`, `~/...`, `*.git`, existing directory)
   → basename as repo, no user
5. else `None`

Invalid characters in name segments are replaced with `-`, and a trailing `.git`
is removed. This differs from the Ruby implementation, which only recognizes a
fixed set of URL shapes.

Examples from `test_32_git_uri.sh`:
- `git@github.com:user/myrepo.git` → `user-myrepo`
- `https://gitlab.com/user/glrepo` → `user-glrepo`
- `git@gitlab.com:user/sshrepo` → `user-sshrepo`
- `ssh://git@git_host:port/user/customsshrepo.git` → `user-customsshrepo`
- `deploy@git.example.com:src/team/project.git` → `deploy-project`
- `git@git.example.com:src/team/project.git` → `src-project`

### `github_pr_details(uri)`
Regex `\Ahttps?://(?:www\.)?github\.com/([^/]+)/([^/]+)/pull/(\d+)/?\z`
(optional `www.`, optional trailing `/`, numeric PR id).
Returns `{user, repo: <repo with trailing .git removed>, pr_id,
git_uri: "https://github.com/<user>/<repo>.git"}`.

### `generate_clone_directory_name(git_uri, custom_name = nil)`
- If `custom_name` non-empty → return it verbatim (no date prefix, no user prefix).
- Else `parsed = github_pr_details(git_uri) || parse_git_uri(git_uri)`; return
  `nil` if unparseable.
- Else `"YYYY-MM-DD-<user>-<repo>"`, or `"YYYY-MM-DD-<repo>"` when `user` is `None`
  (local paths and single-segment URLs).
- No collision resolution is applied to clone names.

### `is_git_uri(arg)` (Rust)
True for `https://`, `http://`, `ssh://`, `git://`, `file:`, `git@`, `/`,
`./`, `../`, `~`, or when the argument contains `github.com` / `gitlab.com`
or ends with `.git`.

### `unique_dir_name` / `resolve_unique_name_with_versioning(tries_path, date_prefix, base)`
Used by `worktree_path` and `try . [name]` (not by clone or `[new]` creation).
- If `date_prefix-base` does not exist in `tries_path` → return `base`.
- If `base` matches `^(.*?)(\d+)$` → bump trailing integer (`n+1`, `n+2`, …)
  until `<stem><num>` with the same date prefix is free; return that base.
  E.g. `feature1` → `feature2`.
- Otherwise append `-2`, `-3`, … to the full dated name (via `unique_dir_name`)
  and return the base part with the date prefix stripped. E.g. `nonum` → `nonum-2`.

---

## 4. Emitted shell script format

Helper `q(str)` = `"'" + str.gsub("'", %q('"'"')) + "'"` (POSIX single-quote
escaping; shell-neutral for bash/zsh/fish via `eval`, and POSIX `sh -c` for Nushell).

`SCRIPT_WARNING = "# if you can read this, you didn't launch try from an alias. run try --help."`

`emit_script(cmds)`:
```
puts SCRIPT_WARNING
print script_text(cmds)
```
`script_text(cmds)`: joins commands with `" && \\\n"`; first line has no indent,
every subsequent line has exactly 2 leading spaces; ends with `"\n"`.
The warning comment is **only** in plain-text mode, never in JSON mode and never
in stdout of `init`.

Example (`exec clone https://github.com/user/repo`):
```
# if you can read this, you didn't launch try from an alias. run try --help.
mkdir -p '/path/tries/2026-12-23-user-repo' && \
  echo 'Using git clone to create this trial from https://github.com/user/repo.' && \
  git clone --depth 1 'https://github.com/user/repo' '/path/tries/2026-12-23-user-repo' && \
  touch '/path/tries/2026-12-23-user-repo' && \
  echo '/path/tries/2026-12-23-user-repo' && \
  cd '/path/tries/2026-12-23-user-repo'
```

`script_target_dir(cmds)` (for JSON `dir`): takes the **last** command starting
with `cd `, strips `cd `, strips ` 2>/dev/null.*\z`, trims, requires leading and
trailing `'` (single-quoted), and unescapes `'"'"'` → `'`. Returns `nil` if no
such `cd` command.

### Optional terminal-manager title commands
`terminal_rename_commands(path)`: `name = File.basename(path).sub(/\A\d{4}-\d{2}-\d{2}-/, '')`,
`label = "try: #{name}"`. Always appended **last** (guarded so a missing CLI is
non-fatal via `|| true`), only when manager env identifies itself:
- `ENV['HERDR_ENV'] == '1'` and non-empty `HERDR_PANE_ID`:
  `command -v herdr >/dev/null 2>&1 && herdr pane report-metadata <q(pane_id)> --source try --title <q(label)> >/dev/null 2>&1 || true`
  plus, if pane ID matches `/:p1\z/` and non-empty `HERDR_WORKSPACE_ID`:
  `command -v herdr >/dev/null 2>&1 && herdr workspace rename <q(workspace_id)> <q(label)> >/dev/null 2>&1 || true`
- else if non-empty `CMUX_SOCKET_PATH` or `CMUX_BUNDLE_ID`:
  `command -v cmux >/dev/null 2>&1 && cmux rename-tab <q(label)> >/dev/null 2>&1 || true`
- else `[]`.

These are appended by `script_cd` (hence cd, mkdir_cd, clone, clone_pr,
worktree, ascend) and by `script_rename`. **Not** emitted by `script_delete`.

---

## 5. Script command templates (exact command arrays)

`<q(x)>` denotes POSIX single-quote escaping of `x`.

### 5.1 `script_cd(path)`
1. `touch <q(path)>`
2. `echo <q(path)>`
3. `cd <q(path)>`
4. `terminal_rename_commands(path)`

### 5.2 `script_mkdir_cd(path)`
1. `mkdir -p <q(path)>`
2. `script_cd(path)`

### 5.3 `script_clone(path, uri)` (Rust)
1. `mkdir -p <shell_quote(path)>`
2. `echo <shell_quote("Using git clone to create this trial from <uri>.")>`
3. `git clone --depth 1 [--no-local] <shell_quote(clone_source(uri))> <shell_quote(path)>`
   (`--no-local` is added for plain local paths because Git ignores `--depth` on local clones;
   `clone_source` expands a leading `~/` to `$HOME/`)
4. `script_cd(path)`

### 5.4 `script_clone_pr(path, uri, pr_id)` (Rust)
`ref = "pull/<pr_id>/head"`
1. `mkdir -p <shell_quote(path)>`
2. `echo <shell_quote("Using git clone to create this trial from <uri> PR #<pr_id>.")>`
3. `git clone --depth 1 <shell_quote(uri)> <shell_quote(path)>`
4. `git -C <shell_quote(path)> fetch --depth 1 origin <shell_quote(ref)>`
5. `git -C <shell_quote(path)> checkout --detach FETCH_HEAD`
6. `script_cd(path)`

### 5.5 `script_worktree(path, repo = nil)`
`r = repo ? q(repo) : nil`, `src = repo || Dir.pwd`.
`worktree_cmd` (verbatim, including nested single quotes):
- with explicit `repo`:
  `/usr/bin/env sh -c 'if git -C <r> rev-parse --is-inside-work-tree >/dev/null 2>&1; then repo=$(git -C <r> rev-parse --show-toplevel); git -C "$repo" worktree add --detach <q(path)> >/dev/null 2>&1 || true; fi; exit 0'`
- without `repo`:
  `/usr/bin/env sh -c 'if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then repo=$(git rev-parse --show-toplevel); git -C "$repo" worktree add --detach <q(path)> >/dev/null 2>&1 || true; fi; exit 0'`

Commands:
1. `mkdir -p <q(path)>`
2. `echo <q("Using git worktree to create this trial from #{src}.")>`
3. `worktree_cmd`
4. `script_cd(path)`

The `rev-parse` guard makes the worktree step a no-op outside a git repo, so
`mkdir -p` + `cd` still work.

### 5.6 `script_delete(paths, base_path)`
`paths` is an array of `{path, basename}` from the TUI (validated inside base).
1. `cd <q(base_path)>`
2. For each item: `test -d <q(item[:basename])> && rm -rf <q(item[:basename])>`
   (uses basename only; POSIX-compatible `test -d`, no subshell wrapper)
3. `cd <q(Dir.pwd)> 2>/dev/null || cd <q(base_path)>`
No terminal-rename commands.

### 5.7 `script_ascend(source, dest, basename, base_path)` (graduate, Ctrl-G)
`symlink_path = File.join(base_path, basename)`.
`is_worktree = File.file?(File.join(source, '.git'))` (a `.git` **file** means
worktree; a `.git` **directory** means regular repo).
1. If worktree: `git worktree move <q(source)> <q(dest)>`; else `mv <q(source)> <q(dest)>`
2. `ln -s <q(dest)> <q(symlink_path)>`
3. `echo <q("Graduated: #{basename} → #{dest}")>` (UTF-8 arrow `→`)
4. `script_cd(dest)`

### 5.8 `script_rename(base_path, old_name, new_name)` (Ctrl-R)
`new_path = File.join(base_path, new_name)`
1. `cd <q(base_path)>`
2. `mv <q(old_name)> <q(new_name)>`
3. `echo <q(new_path)>`
4. `cd <q(new_path)>`
5. `terminal_rename_commands(new_path)`

---

## 6. Command behaviors and error messages

### 6.1 `cmd_clone!(args, tries_path)`
- `git_uri = args.shift`, `custom_name = args.shift` (extra args ignored).
- No `git_uri`: stderr `Error: git URI required for clone command` and
  `Usage: try clone <git-uri> [name]`, `exit 1`.
- Unparseable `git_uri` (no custom name): stderr
  `Error: Unable to parse git URI: <git_uri>`, `exit 1`.
- `path = File.join(tries_path, dir_name)`.
- If `github_pr_details(git_uri)` → `script_clone_pr(path, pr[:git_uri], pr[:pr_id])`;
  else `script_clone(path, git_uri)`.
- Returns command array; caller emits via `emit_output` and exits 0.

### 6.2 `cmd_cd!(args, tries_path, and_type, and_exit, and_keys, and_confirm)`
Order of dispatch:
1. `args.first == "clone"` → `cmd_clone!(args[1..-1] || [], tries_path)`.
2. `args.first` starts with `.` (dot / worktree shorthand):
   - `path_arg = args.shift`, `custom = args.join(' ')`,
     `repo_dir = File.expand_path(path_arg)`.
   - If `path_arg == '.'` and `custom.strip.empty?`: stderr
     `Error: 'try .' requires a name argument` and `Usage: try . <name>`, `exit 1`.
   - `base = custom.strip.empty? ? File.basename(repo_dir) : custom.gsub(/\s+/, '-')`.
   - `date_prefix = Time.now.strftime("%Y-%m-%d")`;
     `base = resolve_unique_name_with_versioning(tries_path, date_prefix, base)`;
     `full_path = File.join(tries_path, "#{date_prefix}-#{base}")`.
   - If `File.exist?(File.join(repo_dir, '.git'))` (file in worktree or directory
     in regular repo) → `script_worktree(full_path, repo_dir)`;
     else → `script_mkdir_cd(full_path)`.
3. `search_term = args.join(' ')`; if `is_git_uri?(search_term.split.first)`
   (URL shorthand, including `try cd <url> [name]` and bare `try <url> [name]`):
   - `git_uri, custom_name = search_term.split(/\s+/, 2)`.
   - `dir_name = generate_clone_directory_name(git_uri, custom_name)`; nil →
     stderr `Error: Unable to parse git URI: <git_uri>`, `exit 1`.
   - PR or normal clone script as in `cmd_clone!`.
4. Otherwise interactive `TrySelector.new(search_term, base_path: tries_path,
   initial_input: and_type, test_render_once: and_exit,
   test_no_cls: (and_exit || (and_keys && !and_keys.empty?)),
   test_keys: and_keys, test_confirm: and_confirm).run`.
   If result nil → return nil (cancellation). Result action mapping:
   - `:delete` → `script_delete(result[:paths], result[:base_path])`
   - `:mkdir` → `script_mkdir_cd(result[:path])` (creates `YYYY-MM-DD-<query>`)
   - `:rename` → `script_rename(result[:base_path], result[:old], result[:new])`
   - `:ascend` → `script_ascend(result[:source], result[:dest], result[:basename], result[:base_path])`
   - `:cancel` → `nil`
   - anything else (`:cd`) → `script_cd(result[:path])`
   (Symlinked entries resolve to their realpath for `:cd`.)

### 6.3 `worktree` / `exec worktree`
`repo = ARGV.shift`; `repo_dir = repo && repo != 'dir' ? File.expand_path(repo) : Dir.pwd`;
`full_path = worktree_path(tries_path, repo_dir, ARGV.join(' '))`;
`emit_output(script_worktree(full_path, repo_dir == Dir.pwd ? nil : repo_dir), output_format)`.

`worktree_path`: base = custom name (non-blank, whitespace → `-`) else
`File.basename(File.realpath(repo_dir))` (fallback `File.basename(repo_dir)`);
then `resolve_unique_name_with_versioning` with today's date prefix;
`File.join(tries_path, "#{date_prefix}-#{base}")`.

**Implementation nuance:** the first positional arg after `worktree` is a
**repo directory path** (or the sentinel `dir` meaning cwd); remaining args are
joined as the custom name. `try worktree myfeature` from a repo treats
`myfeature` as a relative repo path and derives the base name `myfeature` from
it; the guarded `git -C '<cwd>/myfeature' rev-parse` silently fails, so the
script still prints `worktree add` but no actual worktree is added. To target
cwd explicitly and set a name: `try worktree dir cwdname`, or
`try worktree /path/to/repo wtname` (tested in `test_33_versioning.sh`).
The global help and `spec/command_line.md` describe `try worktree <name>`, so a
clean-room implementation must decide whether to match the documented form or
the exact Ruby positional semantics; the tests only assert emitted script text.

### 6.4 TUI validation rules (affect emitted scripts)
- Rename (`finalize_rename`): `new_name = buffer.strip.gsub(/\s+/, '-')`;
  rejects empty (`Name cannot be empty`), slash (`Name cannot contain /`),
  same-as-old (no-op, exits without emitting), existing target
  (`Directory exists: <new_name>`); spaces normalized to dashes.
- Graduate (`finalize_ascend`): `dest = File.expand_path(buffer.strip)`;
  rejects empty (`Destination cannot be empty`), existing dest
  (`Destination already exists: <dest>`), missing parent
  (`Parent directory does not exist: <parent>`). Default dest =
  `<TRY_PROJECTS or parent of tries_path>/<name with YYYY-MM-DD- stripped>`;
  editable via Ctrl-A / Ctrl-K / typing.
- Delete: requires typing exact `YES`; `File.realpath` check ensures each target
  is inside realpath of `tries_path`; multiple items marked with Ctrl-D produce
  one `test -d ... && rm -rf ...` line per item; Ctrl-D twice toggles off;
  Esc / `no` cancels.

---

## 7. `init` and `install`

### Shell detection (`detect_shell`)
1. `ENV["SHELL"]`: contains `fish` → `fish`; `zsh` → `zsh`; `bash` → `bash`;
   basename `nu` or `nushell` → `nu`.
2. `ENV["PSModulePath"]` non-empty → `pwsh`.
3. Parent process via `` `ps c -p #{Process.ppid} -o 'ucomm='` ``:
   contains `fish`/`zsh`/`bash`, basename `nu`/`nushell`, or matches
   `/pwsh|powershell/i` → corresponding shell.
4. else `nil`.

`default_command_name(shell)`: `trycd` for `nu` and `pwsh`, `try` otherwise.

### `cmd_init!(args, tries_path)`
- `script_path = File.expand_path($0)` (embedded absolute path to the CLI).
- `explicit_path` = first arg **only if it starts with `/`**
  (`File.expand_path(args.shift)`); a relative positional path is left in `args`
  and ignored.
- `default_path = tries_path || File.expand_path("~/src/tries")` (typically
  `TRY_PATH` expanded, else `~/src/tries`).
- `shell = detect_shell || 'bash'`.
- `name = extract_option_with_value!(args, '--name') || default_command_name(shell)`
  (last `--name` wins; accepts `--name X` and `--name=X`; can appear before or
  after the path).
- `puts init_snippet(...)`, `exit 0`.

`init_snippet` name validation: must match `/\A[a-zA-Z_][a-zA-Z0-9_-]*\z/`,
else stderr `Error: invalid command name '<name>'`, `exit 1`.
For `nu`, `name == 'try'` → stderr
`Error: 'try' is a Nushell keyword; use --name trycd (or another name).`, `exit 1`.

Invocation prefix in snippets: `TryCompat.self_exec_prefix(script_path)` =
`'/abs/path/to/try'` for compiled binaries (name does not end in `.rb`), else
`/usr/bin/env ruby '/abs/path/to/try.rb'`.

Path argument embedded in snippets (`TRY_PATH` respected at call time unless
explicit path was given):
- bash/zsh: `" --path \"${TRY_PATH:-<default_path>}\""` (or `" --path '<explicit_path>'"`)
- fish: `" --path (if set -q TRY_PATH; echo \"$TRY_PATH\"; else; echo '<default_path>'; end)"`
  (or `" --path '<explicit_path>'"`)
- nu: `" --path (if ('TRY_PATH' in $env) { $env.TRY_PATH } else { '<default_path>' })"`
  (or `" --path '<explicit_path>'"`)
- pwsh: `"$(if ($env:TRY_PATH) { $env:TRY_PATH } else { '<default_path>' })"`
  (or `"'<explicit_path>'"`; passed as `--path $tryPath` in snippet)

The `\"` above are escapes inside the Ruby double-quoted string literals; when
rendered into the snippet with no explicit path, they produce:
- bash/zsh: `--path "${TRY_PATH:-<default_path>}"`
- fish: `--path (if set -q TRY_PATH; echo "$TRY_PATH"; else; echo '<default_path>'; end)`
- nu: `--path (if ('TRY_PATH' in $env) { $env.TRY_PATH } else { '<default_path>' })`
- pwsh: `$tryPath = $(if ($env:TRY_PATH) { $env:TRY_PATH } else { '<default_path>' })`
With an explicit absolute path, every shell gets `--path '<explicit_path>'`
(pwsh: `$tryPath = '<explicit_path>'`).

**Exact snippets** (`<EXEC>` = `self_exec_prefix`, `<PATHARG>` = path arg above,
`<NAME>` = command name):

Bash / zsh:
```sh
<NAME>() {
  local out
  out=$(<EXEC> exec --path <PATHARG> "$@" 2>/dev/tty)
  if [ $? -eq 0 ]; then
    eval "$out"
  else
    echo "$out"
  fi
}
```

Fish:
```fish
function <NAME>
  set -l out (<EXEC> exec --path <PATHARG> $argv 2>/dev/tty | string collect)
  if test $pipestatus[1] -eq 0
    eval $out
  else
    echo $out
  end
end
```
No bash-isms (`$()`, `$?`); must pass `fish --no-execute`.

Nushell (`def --env` so the caller's cwd changes; `--format json`,
`from json`, `^sh -c $res.script` for side effects, then `cd $res.dir`;
stderr passes through to terminal):
```nu
def --env <NAME> [
  ...args: string
  --and-keys: string
  --and-type: string
  --and-confirm: string
  --and-exit
] {
  let extra = (
    (if $and_keys != null { ['--and-keys' $and_keys] } else { [] })
    ++ (if $and_type != null { ['--and-type' $and_type] } else { [] })
    ++ (if $and_confirm != null { ['--and-confirm' $and_confirm] } else { [] })
    ++ (if $and_exit { ['--and-exit'] } else { [] })
  )
  let res = (^<EXEC> exec --path <PATHARG> ...$extra ...$args --format json | from json)
  if $res.ok {
    ^sh -c $res.script
    cd $res.dir
  } else {
    print $res.message
  }
}
```
Note: `^` before `<EXEC>`; in the Ruby source this renders as
`^/usr/bin/env ruby '/.../try.rb' ...` (or `^'/.../try'`).

PowerShell:
```powershell
function <NAME> {
  $tryPath = <PATHARG>
  $tempErr = [System.IO.Path]::GetTempFileName()
  $out = & <q(script_path) or "ruby '<script_path>'"> exec --path $tryPath @args 2>$tempErr
  if ($LASTEXITCODE -eq 0) {
    $out | Invoke-Expression
  } else {
    Get-Content $tempErr | Write-Host
    $out | Write-Output
  }
  Remove-Item $tempErr -ErrorAction SilentlyContinue
}
```

### `cmd_install!(args, tries_path)`
Same `script_path`, `explicit_path` (absolute only), `default_path`, `shell =
detect_shell` (**no `'bash'` fallback**), `name`, `rc_file =
shell_rc_file(shell)`, `snippet = init_snippet(...)`.

`shell_rc_file(shell)`:
| shell | rc file |
|---|---|
| `nu` | `~/.config/nushell/config.nu` |
| `fish` | `~/.config/fish/config.fish` |
| `zsh` | `~/.zshrc` |
| `bash` | `~/.bashrc` if it exists, else `~/.bash_profile` |
| `pwsh` | `ENV["PROFILE"]`, else `Documents/PowerShell/Microsoft.PowerShell_profile.ps1` on Windows (`USERPROFILE` or `Dir.home`), else `~/.config/powershell/Microsoft.PowerShell_profile.ps1` |
| nil | nil |

Error / status messages (all stderr):
- No rc file (unknown shell):
  `Error: could not determine shell config file`
  `Your shell was detected as: <shell || 'unknown'>`
  `Run 'try init' and manually add the output to your shell config.`
  exit 1.
- Already installed (rc file exists and contains `# try shell integration`):
  `try is already installed in <rc_path>`
  `To reinstall, remove the '# try shell integration' block first.`
  exit 0.
- Read-only rc file:
  `Warning: <rc_path> is read-only, skipping.`
  `Run 'try init' and manually add the output to your shell config.`
  exit 1.
- Success: creates parent dirs (`TryCompat.mkdir_p`), appends
  `"\n# try shell integration\n#{snippet}"`, prints
  `Added try shell integration to <rc_path>` and either
  `Restart your shell or run: source <rc_path>` (non-pwsh) or
  `Restart your shell or run: . $PROFILE` (pwsh); exit 0.
`install` prints no snippet to stdout.

`--help` installation examples:
- bash/zsh: `eval "$(try init ~/src/tries)"`
- fish: `eval (try init ~/src/tries | string collect)`
- nushell: `try init | save -f ~/.config/nushell/try.nu`, then
  `source ~/.config/nushell/try.nu` in `config.nu`
- keyword-safe: `eval "$(try init --name trycd)"`

---

## 8. JSON output mode (`--format json`)

`emit_output(cmds, format)` when `format == 'json'` prints **one line** to stdout
(no warning comment):
```json
{"ok":true,"dir":<json_string(script_target_dir(cmds))>,"script":<json_string(script_text(cmds))>}
```
- `script` is the exact plain-text script **including** its trailing `\n`,
  escaped for JSON (`\`, `"`, `\n`, `\r`, `\t`); it contains `&& \` line
  continuations and 2-space indents, and excludes the warning header.
- `dir` is `script_target_dir(cmds)` (may be `null`), i.e. the final `cd`
  target — used by Nushell's `cd $res.dir`. For `script_delete`, this is the
  restored PWD.
- On cancellation (`cmd_cd!` returns nil): `emit_cancelled('json')` prints
  `{"ok":false,"message":"Cancelled."}` and **exits 0** (plain-text mode prints
  `Cancelled.` and **exits 1**).
- Errors in `cmd_clone!` / `cmd_cd!` dot / `init` still write to stderr and exit
  1 regardless of `--format`.

---

## 9. Environment variables

| Variable | Meaning |
|---|---|
| `TRY_PATH` | Default tries root (`~/src/tries` if unset); `TrySelector::TRY_PATH` read at load time, overridden by `--path` |
| `TRY_PROJECTS` | Graduate destination (default: parent of `tries_path`, i.e. `File.dirname(@base_path)`); used in TUI dialog hint (`$TRY_PROJECTS` vs `parent of $TRY_PATH`) |
| `HOME` | Resolves `~/src/tries` and shell rc paths |
| `SHELL` | Shell detection for `init` / `install` |
| `PSModulePath` | Detect PowerShell (`pwsh`) |
| `PROFILE` | PowerShell profile path for `install` |
| `USERPROFILE` | Windows pwsh profile base |
| `NO_COLOR` | Non-empty disables ANSI colors |
| `HERDR_ENV`, `HERDR_PANE_ID`, `HERDR_WORKSPACE_ID` | Herdr identification; `HERDR_ENV=1` + non-empty `HERDR_PANE_ID` enables guarded `herdr pane report-metadata`; `:p1` suffix + workspace id enables `herdr workspace rename` |
| `CMUX_SOCKET_PATH`, `CMUX_BUNDLE_ID` | cmux identification; either non-empty enables guarded `cmux rename-tab` |
| `TRY_WIDTH`, `TRY_HEIGHT` | TUI dimensions (test runner sets 80x24) |

---

## 10. Undocumented test hooks

`--and-type VALUE`: initial input text into the selector (spaces → `-`).
`--and-exit`: render once and exit.
`--and-keys SPEC`: feed key sequence; token mode if spec contains `,` or matches
`/^[A-Z\-]+$/`, otherwise raw character mode (recognizing 3-char `\e[` escapes).
Token names: `UP`, `DOWN`, `LEFT`, `RIGHT`, `ENTER`, `ESC`, `BACKSPACE`,
`CTRL-A/B/D/E/F/G/H/K/N/P/R/T/U/W`, `DELETE`, `TYPE=<text>`; single-char tokens
pass through.
`--and-confirm VALUE`: preset delete confirmation text.
`--format json`: JSON mode.

---

## 11. Exit codes summary

| Code | When |
|---|---|
| 0 | `--help`/`-h`, `--version`/`-v`, successful script/JSON emission, `init` success, `install` success/already installed, cancellation in `--format json` |
| 1 | `Cancelled.` in plain-text mode; `Error: git URI required for clone command`; `Error: Unable to parse git URI: <uri>`; `Error: 'try .' requires a name argument`; `Error: invalid command name '<name>'`; Nushell `try` keyword error; `install` unknown shell or read-only rc |
| 2 | No command given (`try` with no args after options) — prints global help |

---

## 12. Spec test coverage map

| Test file | Contract areas |
|---|---|
| `test_01_basic.sh` | `--help`, `-h`, `--version`, `-v`; unknown arg opens selector |
| `test_03_commands.sh` | `init` defines `try()`; `exec clone` emits `git clone` + `cd '`; `exec` ≡ `exec cd` |
| `test_05_script_format.sh` | warning `#` header; `git clone --depth 1 'url'` (Rust differs from Ruby's `git clone 'url'`); `&& \` chaining; `  cd '` 2-space indent; `touch '` + `cd '<tries>` for selection |
| `test_06_path_option.sh` | `--path` / `--path=` override; empty tries dir does not crash (exit 0 or 1) |
| `test_07_clone_naming.sh` | `.git` stripped; `YYYY-MM-DD-user-repo`; custom name overrides; target path in `git clone` |
| `test_09_new_entry.sh` | `[new]` / unmatched query produces `mkdir ... YYYY-MM-DD-<query>` + `cd '` |
| `test_12_worktree.sh` | `worktree add`; date prefix; non-git dir still `mkdir`; `try . <name>`; bare `try .` error mentions `name` |
| `test_14_init_shells.sh` | bash `try() {`, `--path '<path>'`, fish `function try`, real full binary path embedded |
| `test_15_url_shorthand.sh` | `exec cd <url>`, `exec cd <url> <name>`, bare `exec <url>` all clone |
| `test_16_delete.sh` | Esc / Ctrl-D+Esc / `no` cancel; `Ctrl-D,ENTER,YES,ENTER` emits `rm -rf`, `cd '<base>' &&`, `test -d '`, PWD restore `cd ... || cd ...`, no subshell-wrapped restore, basename in `rm -rf '2025-`, multi-delete ≥2 `rm -rf`, double Ctrl-D toggles |
| `test_31_rename.sh` | Ctrl-R dialog (Rename, pencil emoji, pre-filled date, Enter: Confirm, Esc: Cancel, separator `─`, Current:/New name:); `mv` old/new, `cd '<base>'`, `cd ...newname`, slash rejected, footer hint |
| `test_32_git_uri.sh` | all URI forms, `.git` stripping, unparseable exits non-zero, `is_git_uri?` for gitlab.com/`.git`, single-quoted paths |
| `test_33_versioning.sh` | no collision, numeric bump `feature1`→`feature2`, non-numeric `nonum`→`nonum-2`, explicit repo worktree, `worktree dir cwdname` |
| `test_34_shell_init.sh` | `SHELL=fish`, `SHELL=zsh`, `--path` space and `=` forms |
| `test_35_rename_validation.sh` | empty/whitespace/collision/same-name/slash rejected; spaces → dashes |
| `test_36_shell_eval.sh` | bash/zsh/fish eval init and `exec`; fish syntax valid; no bash-isms in fish init |
| `test_37_graduate.sh` | Ctrl-G cancel/Enter; `mv`, `ln -s`, `cd`, date-prefix strip, `Graduated:`; `TRY_PROJECTS`; parent-of-tries default; no-date entry keeps name; `git worktree move` for `.git` file only; edited destination; E2E symlink + content; selecting symlink cds to realpath; `🔗` icon |
| `test_38_tab_title.sh` | no manager env → no rename cmds; Herdr pane subtitle + `:p1` workspace rename with `try: alpha`; cmux `rename-tab 'try: alpha'`; `command -v` guard + `|| true` |
| `test_39_pr_url.sh` | PR URL clone: `git clone --depth 1 'https://github.com/tobi/try.git'`, `fetch --depth 1 origin 'pull/124/head'`, `checkout --detach FETCH_HEAD`, dir `YYYY-MM-DD-tobi-try` without PR suffix; bare PR URL shorthand (Rust differs from Ruby on the depth flag) |
| `test_40_nushell.sh` | `def --env trycd`, `--format json`, `--name try` keyword error, `--name trycd` for bash/fish, JSON ok/dir/script on selection, JSON ok:false + exit 0 on ESC, nu end-to-end `pwd` change and cancel |
