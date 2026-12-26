# Control key tests using tmux for real key injection
# Tests: Ctrl-G graduate dialog, Ctrl-C cancel

section "tmux-control-keys"

source "$(dirname "$0")/tmux_helpers.sh"

CTRL_TEST_DIR=$(mktemp -d)
mkdir -p "$CTRL_TEST_DIR/2025-11-01-first" "$CTRL_TEST_DIR/2025-11-02-second"

# Test: Ctrl-G opens the graduate dialog
tui_start "$TRY_CMD --path='$CTRL_TEST_DIR' exec"
tui_wait 0.3
tui_send C-g
tui_wait 0.2
tui_capture
if echo "$TUI_LAST_OUTPUT" | grep -qi "Graduate"; then
    pass
else
    fail "Ctrl-G should open the graduate dialog" "Graduate in output" "$TUI_LAST_OUTPUT"
fi

# Test: Ctrl-C cancels the selector with no shell script
tui_start "$TRY_CMD --path='$CTRL_TEST_DIR' exec"
tui_wait 0.3
tui_send C-c
tui_wait 0.3
tui_capture
if echo "$TUI_LAST_OUTPUT" | grep -qE 'cd |mv |rm -rf|mkdir -p'; then
    fail "Ctrl-C should cancel without generating a script" "no shell script" "$TUI_LAST_OUTPUT"
else
    pass
fi

# Cleanup
rm -rf "$CTRL_TEST_DIR"
