# Nushell and keyword-safe command name tests
# Spec: init_spec.md

section "nushell"

# Test: Nushell shell emits def --env trycd
output=$(SHELL=/usr/bin/nu try_run init "$TEST_TRIES" 2>&1)
if echo "$output" | grep -q "def --env trycd"; then
    pass
else
    fail "SHELL=nu should emit def --env trycd" "def --env trycd" "$output" "init_spec.md"
fi

# Test: Nushell init uses --format json
if echo "$output" | grep -q -- "--format json"; then
    pass
else
    fail "Nushell init should use --format json" "--format json" "$output" "init_spec.md"
fi

# Test: Nushell rejects 'try' as a command name
output=$(SHELL=/usr/bin/nu try_run init --name try "$TEST_TRIES" 2>&1)
if echo "$output" | grep -q "Nushell keyword"; then
    pass
else
    fail "Nushell init --name try should explain keyword conflict" "Nushell keyword" "$output" "init_spec.md"
fi

# Test: --name works for bash
output=$(SHELL=/bin/bash try_run init --name trycd "$TEST_TRIES" 2>&1)
if echo "$output" | grep -q "trycd() {"; then
    pass
else
    fail "bash init --name trycd should define trycd" "trycd() {" "$output" "init_spec.md"
fi

# Test: --name works for fish
output=$(SHELL=/usr/bin/fish try_run init --name trycd "$TEST_TRIES" 2>&1)
if echo "$output" | grep -q "function trycd"; then
    pass
else
    fail "fish init --name trycd should define trycd" "function trycd" "$output" "init_spec.md"
fi

# Test: --format json emits ok, dir, and script on selection
output=$("$TRY_BIN_PATH" exec --path "$TEST_TRIES" --and-keys ENTER --format json 2>/dev/null)
if echo "$output" | grep -q '"ok":true' && echo "$output" | grep -q '"dir":' && echo "$output" | grep -q '"script":'; then
    pass
else
    fail "exec --format json should emit ok, dir, and script" "ok/dir/script" "$output" "init_spec.md"
fi

# Test: --format json emits ok:false on cancellation with exit code 0
output=$("$TRY_BIN_PATH" exec --path "$TEST_TRIES" --and-keys ESC --format json 2>/dev/null)
exit_code=$?
if [ $exit_code -eq 0 ] && echo "$output" | grep -q '"ok":false' && echo "$output" | grep -q '"message":"Cancelled."'; then
    pass
else
    fail "cancelled exec --format json should emit ok:false and exit 0" '{"ok":false,"message":"Cancelled."}' "$output (exit=$exit_code)" "init_spec.md"
fi

# --- end-to-end Nushell tests ---

if command -v nu >/dev/null 2>&1; then
    NU_DIR=$(mktemp -d)
    NU_TARGET="$NU_DIR/2025-01-01-alpha"
    mkdir -p "$NU_TARGET"

    NU_INIT=$(SHELL=/usr/bin/nu "$TRY_BIN_PATH" init --path "$NU_DIR" 2>/dev/null)

    # Test: Nushell can source init and defines trycd
    nu_out=$(cd "$TEST_ROOT" && nu -c "$NU_INIT; scope commands | where name == trycd | length" 2>&1)
    if [ "$nu_out" = "1" ]; then
        pass
    else
        fail "Nushell init should define trycd command" "1" "$nu_out" "init_spec.md"
    fi

    # Test: trycd in Nushell changes the caller's working directory
    nu_out=$(cd "$TEST_ROOT" && nu -c "$NU_INIT; trycd --and-keys ENTER; pwd" 2>/dev/null | tail -n 1)
    if [ "$nu_out" = "$NU_TARGET" ]; then
        pass
    else
        fail "trycd should change Nushell working directory" "$NU_TARGET" "$nu_out" "init_spec.md"
    fi

    # Test: trycd cancellation leaves the working directory unchanged
    nu_out=$(cd "$TEST_ROOT" && nu -c "$NU_INIT; trycd --and-keys ESC; pwd" 2>/dev/null | tail -n 1)
    if [ "$nu_out" = "$TEST_ROOT" ]; then
        pass
    else
        fail "cancelled trycd should keep Nushell working directory" "$TEST_ROOT" "$nu_out" "init_spec.md"
    fi

    rm -rf "$NU_DIR"
else
    pass  # skip
    pass  # skip
    pass  # skip
fi
