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

The spec suite passes 409/409 tests against `target/release/trycd`.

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

## Layout

- `src/main.rs` — CLI parsing, command dispatch, init/install snippets, JSON mode
- `src/tui.rs` — ratatui `Buffer`/`Backend` rendering, input field, key handling, dialogs
- `src/fuzzy.rs` — subsequence scoring and highlight positions
- `src/dirs.rs` — directory loading, scoring, git URI parsing, collision versioning
- `src/script.rs` — POSIX command emission shared by all shells
- `src/shell.rs` — shell detection and init snippet generation
- `notes/` — research notes from the port
