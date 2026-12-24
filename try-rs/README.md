# try-rs

A Rust CLI and ratatui terminal UI for `try`, the ephemeral workspace manager.
It replaces the Ruby script with a single compiled binary.
Dependencies are `ratatui` 0.30 and `crossterm` 0.29 (added with `cargo add ratatui crossterm`).
Interactive mode uses `ratatui::Terminal<CrosstermBackend>` and the `crossterm::event` loop.
Test mode uses a ratatui backend that writes the exact ANSI framing in the spec suite.

## Build

```bash
cd try-rs
cargo build --release
# binary: target/release/trycd
```

Run the unit tests and the repository spec suite:

```bash
cargo test
bash ../spec/tests/runner.sh target/release/trycd
```

`cargo test` passes all unit tests. The shared spec suite still asserts the
old non-shallow `git clone` command string in three tests.

## Shell integration

The binary is named `trycd` so it works in every shell. `try` is a parser keyword
in Nushell and PowerShell, so those shells cannot define a command with that name.
Bash, Zsh, and Fish can also use `--name try` if you prefer.

Add one line to your shell config:

- Bash / Zsh:

  ```bash
  eval "$(/path/to/trycd init)"
  ```

- Fish:

  ```fish
  /path/to/trycd init | source
  ```

- Nushell:

  ```nu
  /path/to/trycd init | save -f ~/.config/nushell/try.nu
  ```
  Add `source ~/.config/nushell/try.nu` to `~/.config/nushell/config.nu`.
  Then run `trycd`.

Run `setup.sh` to build, symlink `trycd` into `~/.local/bin`, and print the
shell config lines:

```bash
./setup.sh              # ~/.local/bin/trycd
./setup.sh --global     # /usr/local/bin/trycd (uses sudo if needed)
TRY_BIN_DIR=/some/dir ./setup.sh
```

Or let the binary install the hook for your detected shell:

```bash
trycd install
```

In Nushell, `trycd` uses `def --env`, `exec --format json`, and `cd $res.dir`
to change your current directory. Side effects run through `sh -c $res.script`.

## Usage

```bash
trycd                              # interactive selector
trycd project                      # selector with initial filter
trycd clone https://github.com/u/r # clone into a dated directory
trycd worktree mybranch            # create a git worktree
trycd --help                       # full help
```

Keyboard: `↑/↓` or `Ctrl-P/N` navigate, `Enter` select, `Ctrl-R` rename,
`Ctrl-G` graduate, `Ctrl-D` mark for deletion, `Ctrl-T` create new, `Esc` cancel.

### Cloning

`clone` always uses `git clone --depth 1` (shallow). For plain local paths it also
passes `--no-local`, because Git otherwise ignores `--depth` for local clones.
GitHub PR URLs fetch the PR ref with `--depth 1` as well.

Any Git source works, including Azure DevOps, self-hosted servers, and local repos:

```bash
trycd clone https://dev.azure.com/org/project/_git/repo
trycd clone git@ssh.dev.azure.com:v3/org/project/repo
trycd clone https://git.internal.company/repo.git
trycd clone /path/to/local/repo
trycd clone file:///path/to/local/repo
trycd /path/to/local/repo        # URL/path shorthand
```

## Layout

- `src/main.rs` — CLI parsing, command dispatch, init/install snippets, JSON mode
- `src/tui.rs` — ratatui `Buffer`/`Backend` rendering, input field, key handling, dialogs
- `src/fuzzy.rs` — subsequence scoring and highlight positions
- `src/dirs.rs` — directory loading, scoring, git URI parsing, collision versioning
- `src/script.rs` — POSIX command emission shared by all shells
- `src/shell.rs` — shell detection and init snippet generation
- `notes/` — research notes from the port
