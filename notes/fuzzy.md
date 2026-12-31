# Fuzzy scoring and highlight positions — Rust port specification

Authoritative sources (in priority order):

1. `lib/fuzzy.rb` — actual scoring algorithm and `positions` output (this is what tests run).
2. `try.rb` `load_all_tries` (lines 200–242), `get_tries` (265–282), `formatted_entry_name` (548–573), `highlight_with_positions` (575–594), `render_entry_line` (495–531), `truncate_with_ansi` (627–648) — base score, limits, and rendering.
3. `lib/tui.rb` `Palette::HIGHLIGHT` (95), `Text.highlight`/`Text.dim`/`Text.wrap` (258–281), `ANSI` constants (61–66), `colors_enabled?` (27) — exact ANSI styling.
4. `spec/fuzzy_matching.md`, `spec/token_system.md`, `spec/tests/test_10_fuzzy.sh`, `spec/tests/test_26_fuzzy_highlight.sh`, `test/fuzzy_test.rb` — behavioral contracts.

**Important:** `spec/fuzzy_matching.md` has a pseudo-code and worked examples that disagree with `lib/fuzzy.rb`. The implementation is authoritative. The differences are listed in §11.

---

## 1. Data model

For each candidate directory:

```
text        : String  // basename (directory entry name), original case
text_lower  : String  // text.downcase (Unicode-aware lowercase)
base_score  : f64     // contextual score, supplied by caller; default 0.0
```

`Fuzzy::Entry` is `(data, text, text_lower, base_score)`. `Fuzzy#match(query)` accepts `query.to_s` and lowercases it once: `query_lower`, `query_chars: Vec<char>`.

Input sets (from `try.rb#load_all_tries`):
- Scan `@base_path` with `Dir.foreach` (raw filesystem order). Skip entries starting with `.`, entries whose `File.stat` raises `ENOENT`/`EACCES`, and non-directories. Symlinks to directories are included (`text` = symlink basename; `path` = `File.realpath`).
- `text` and `entry.text.length` are **character counts**, not byte counts. Rust must use `Vec<char>` / `.chars().count()`, never `String::len()`.

## 2. Base (contextual) score — `try.rb` lines 219–225

```
hours_since_access = (now - stat.mtime) / 3600.0        // f64, seconds / 3600
base_score         = 3.0 / sqrt(hours_since_access + 1.0)
if text matches /^\d{4}-\d{2}-\d{2}-/ { base_score += 2.0 }
```

- Date prefix regex: first 10 chars are ASCII digits/dashes in pattern `DDDD-DD-DD-` (i.e. `^[0-9]{4}-[0-9]{2}-[0-9]{2}-`), 11-char prefix. It is a syntax check only — no date validity check.
- `mtime`, not `ctime`/`atime`, is used despite the spec calling it "last accessed".
- `hours_since_access = 0` → `+3.0`; 1 h → `≈ +2.121`; 24 h → `+0.6`; 168 h → `≈ +0.230`.
- Future `mtime` with `hours_since_access <= -1.0` causes `Math::DomainError` in Ruby (Rust: `sqrt` of negative → `NaN`). For `-1 < hours < 0`, recency bonus exceeds 3.0.

## 3. Character matching (`Fuzzy::MatchResult#calculate_match`)

Greedy left-to-right **subsequence** match of `query_chars` against `text_lower`:

```
positions  : Vec<usize> = []
score      : f64 = entry.base_score
if query_chars.is_empty():
    return (score, positions)          // matches ALL entries, no bonuses, no multipliers

last_pos   : isize = -1
pos        : usize = 0                 // search cursor in text_lower, char indices
for qc in query_chars:
    found = first index i >= pos with text_lower[i] == qc
    if none: return None               // entry filtered out (incomplete match)
    positions.push(found)
    score += 1.0                                            // base match point
    if found == 0 || is_word_boundary(text_lower[found - 1]):
        score += 1.0                                        // word boundary bonus
    if last_pos >= 0:
        gap = found - last_pos - 1                          // skipped chars between matches
        score += SQRT_TABLE[gap] if gap < 64 else 2.0 / sqrt(gap + 1)
    last_pos = found
    pos = found + 1
```

Where `is_word_boundary(c) = c` does **not** match `/[a-z0-9]/`, i.e. `!c.is_ascii_alphanumeric()` on `text_lower[found-1]` (Rust equivalent: `!c.is_ascii_alphanumeric()`; equivalent to `WORD_BOUNDARY_RE = /[^a-z0-9]/` in Ruby). Position 0 is unconditionally a boundary. Underscore `_`, hyphen `-`, spaces, punctuation, and all non-ASCII characters count as boundaries.

`SQRT_TABLE[n] = 2.0 / sqrt((n + 1) as f64)` for `n = 0..=64`; the code uses it only for `gap < 64` (indices 0..=63) and computes the identical formula directly for `gap >= 64`. So the proximity term is simply `2.0 / sqrt(gap + 1)` for every gap: gap 0 → 2.0, gap 1 → ≈1.4142, gap 5 → ≈0.8165. No backtracking: each query char takes the earliest possible occurrence after the previous match.

`positions` are 0-based **character** indices into `entry.text` (ascending, strictly increasing, length = `query_chars.len()`), pointing at the matched chars in the original-cased string.

## 4. Exact final score formula

For a non-empty query that matches in full, let `p_0 < p_1 < ... < p_{q-1}` be `positions`, `q = query_chars.len()`, `N = entry.text.chars().count()`:

```
raw = base_score
      + Σ_{k=0..q-1} [ 1.0
                       + (1.0 if p_k == 0 or !text_lower[p_k - 1].is_ascii_alphanumeric() else 0.0)
                       + (2.0 / sqrt(p_k - p_{k-1})       if k > 0 else 0.0) ]   // gap+1 = p_k - p_{k-1}

density        = q / (p_{q-1} + 1)
length_penalty = 10.0 / (N + 10.0)

score = raw * density * length_penalty
```

Note `gap + 1 = p_k - p_{k-1}` because `gap = p_k - p_{k-1} - 1`.

For an empty query: `score = base_score`, `positions = []` (no multipliers at all).

**Critical:** multipliers apply to the **entire** accumulated `score`, including `base_score` (recency + date bonus). Date prefix and recency bonuses are NOT added after the multipliers in the implementation. Because `density <= 1` and `length_penalty <= 1`, contextual bonuses are attenuated by both multipliers whenever a non-empty query is present. Compare: with empty query `base_score` is unattenuated.

Both multipliers are strictly positive, so any full subsequence match has `score > 0` when `base_score >= 0`. Non-matches return `None` and are excluded.

## 5. Ordering, limit, and result caching

- `MatchResult#each` computes `(score, positions)` for every entry, skips `None`, then `results.sort_by! { |_,_,score| -score }` — **descending by score only**, no secondary key. Ruby's `sort_by!` is not guaranteed stable; Rust `sort_by(|a, b| b.score.total_cmp(&a.score))` is stable (as in the existing `try-rs/src/fuzzy.rs`). Tie order may differ from MRI when equal scores occur.
- `.limit(n)` is applied **after** sorting: if `@limit && @limit < results.length`, take the first `n` results. `try.rb#get_tries` sets `max_results = [terminal_height - 6, 3].max` (≥ 3).
- Yields `(original_entry_data, positions, score)`.
- `try.rb#get_tries` caches results keyed on `@search.text` and invalidates `@fuzzy` on directory changes.
- UI metadata shows `format('%.1f', entry.score)` (score rounded to 1 decimal) alongside relative mtime.

## 6. Highlight positions and rendering

`Fuzzy` returns `positions: Vec<usize>` only; `try.rb` turns them into ANSI-styled text.

Colors (from `lib/tui.rb`):
- `Text.highlight(s)` = `"\x1b[1;33m" + s + "\x1b[39m\x1b[22m"` (bold yellow, reset fg + reset intensity), wrapped around non-empty `s`.
- `Text.dim(s)` = `"\x1b[38;5;245m" + s + "\x1b[39m"`.
- `Palette::SELECTED_FG = "\x1b[38;5;255m"`; `selected_foreground` returns it only if `Tui.colors_enabled?`.
- `Tui.colors_enabled?` = `ENV["NO_COLORS"].to_s.empty?` (any non-empty `NO_COLORS` disables all color wrapping, returning plain text; positions are still computed identically).

`formatted_entry_name(entry, selected:)`:

Case A — basename matches `/^(\d{4}-\d{2}-\d{2})-(.+)$/` (date prefix, at least one char after the hyphen):
- `date_part` = first 10 chars (`YYYY-MM-DD`), index 0..9; `hyphen` at index 10; `name_part` = chars from index 11; `date_len = 11`.
- `date_part` rendered with `Text.dim` unless `selected` (then plain). **Positions 0..9 are never highlighted visually.**
- `hyphen`:
  - if `positions.contains(10)`: `Text.highlight("-")`, then append `selected_foreground` if `selected` (restores selected-row fg after the intensity/fg reset);
  - else if `selected`: plain `"-"`;
  - else: `Text.dim("-")`.
- `name_part` → `highlight_with_positions(name_part, positions, offset=11, selected: selected)`.

Case B — otherwise:
- `highlight_with_positions(basename, positions, offset=0, selected: selected)`.

`highlight_with_positions(text, positions, offset, selected)`:
```
pos_set = Set(positions)
i = 0
while i < text.chars.len():
    if pos_set.contains(i + offset):
        batch_start = i
        i += 1
        while i < text.chars.len() && pos_set.contains(i + offset): i += 1
        result += Text.highlight(text.chars[batch_start..i].concat())   // one span per contiguous run
        if selected: result += selected_foreground
    else:
        result += text.chars[i]
        i += 1
```
Because `positions` is strictly increasing, this emits one bold-yellow span per contiguous run of matched characters; unmatched characters are emitted verbatim (they inherit the row's foreground/background).

Truncation (`render_entry_line`):
- Row prefix width = 5 (`"→ "` or `"  "` + icon + `" "`). `max_name_width = width - 5 - 1 = width - 6`.
- If `plain_name.chars().count() > max_name_width && max_name_width > 2`: `display = truncate_with_ansi(rendered_name, max_name_width - 1) + "…"` (ellipsis U+2026, one visible char). Otherwise `display = rendered_name`.
- `truncate_with_ansi` walks chars, copying ANSI escape sequences byte-by-byte until `m`, and counts only visible chars; it breaks once `visible_count >= max_length`. It does **not** close an open ANSI span, so truncation inside a highlighted run can leave unclosed SGR state. Rust should replicate this if byte-exact ANSI parity is required; otherwise close open spans for cleanliness.
- Right-side metadata (`relative_time, score:.1f`) is written to a lower layer and overwritten by the name on overlap; it does not affect highlight positions.
- Selection row prefix `"→ "` also uses `Text.highlight` (bold yellow) followed by `selected_foreground`, and the selected row background is `\x1b[48;5;238m` with fg `\x1b[38;5;255m`; marked-for-deletion background is `\x1b[48;5;52m`.

Token-system view (`spec/token_system.md`, conceptual equivalent, not the current code path): `{b}` = bold + yellow, `{/b}` = reset bold + foreground, `{dim}` = gray, `{/fg}` = reset fg. Example: `"2025-11-29-test"`, query `"te"` → `"2025-11-29-{b}te{/b}st"` (positions `[11, 12]`).

## 7. Worked example (exact breakdown, `lib/fuzzy.rb` behavior)

`text = "2025-11-29-project"` (18 chars), `query = "pro"`, `mtime` 1 hour ago → `base_score = 3/sqrt(2) + 2 ≈ 4.121320343559642`.
Matches at `[11, 12, 13]` (`p`, `r`, `o` after `"2025-11-29-"`):
- char `p` at 11: `+1.0` (prev `'2'` alnum, no boundary), no proximity (first match)
- char `r` at 12: `+1.0`, no boundary, gap 0 → `+2.0/sqrt(1) = +2.0`
- char `o` at 13: `+1.0`, no boundary, gap 0 → `+2.0`
- `raw = 4.121320343559642 + 7.0 = 11.121320343559642`
- `density = 3 / (13 + 1) = 3/14 ≈ 0.2142857143`
- `length_penalty = 10 / (18 + 10) = 10/28 ≈ 0.3571428571`
- `score = 11.121320343559642 * (3/14) * (10/28) ≈ 0.9276520671091563`

## 8. Golden test vectors (verified against `lib/fuzzy.rb`)

Each row: `(text, base_score, query) -> (positions, score)`.

```
("2025-11-29-project",     3/sqrt(2)+2, "pro")  -> ([11,12,13],   0.9276520671091563)
("my-old-project",         3/sqrt(25),  "pro")  -> ([7,8,9],      1.075)
("2024-01-15-project-alpha", 3.0,       "proj") -> ([11,12,13,14], 1.0980392156862746)
("foo-bar",                0.0,         "b")    -> ([4],          0.23529411764705885)
("project",                0.0,         "proj") -> ([0,1,2,3],    6.470588235294118)
("p-r-o-j-e-c-t",          0.0,         "proj") -> ([0,2,4,6],    3.0416498601538593)
("alpha",                  0.0,         "A")    -> ([0],          1.3333333333333333)
("2025-11-29-test",        0.0,         "te")   -> ([11,12],      0.3076923076923077)
("café-x",                 0.0,         "éx")   -> ([3,5],        0.9196278254943947)
("a_b",                    0.0,         "b")    -> ([2],          0.5128205128205128)
("2024-01-15-project-alpha", 3.0,       "")     -> ([],           3.0)
("anything",               0.0,         "xyz")  -> None (filtered out)
```

Note: `"café-x"` uses **char** indices: `c0 a1 f2 é3 -4 x5`; in UTF-8 bytes `é` occupies 2 bytes so byte offsets would be `[4, 6]` — wrong.

## 9. Edge cases

1. **Empty query** → all entries returned with `base_score` only and empty `positions`; sorted descending by `base_score`. No highlight styling. In the UI, `show_create_new = !@search.text.empty?`, so the create-new line is absent for an empty query.
2. **Incomplete / partial match** → any query char without a later occurrence in `text_lower` filters the entry out (`None`). All query chars must match in order. No backtracking on repeated chars (e.g., `"aaa"` fails on `"aa"`).
3. **Query longer than text** can never match (positions strictly increasing).
4. **Case insensitivity** via `downcase` on both sides; query chars are lowercased once. ASCII: exact. Non-ASCII: Ruby full Unicode downcase and Rust `str::to_lowercase()` agree for most characters; rare locale/Turkish dotted-I mappings may differ. Highlight positions still index the original-cased `text`.
5. **Whitespace in query** is literal: a space in the query must match a space char in the basename; there is no tokenization or multi-word splitting (despite `test_26_fuzzy_highlight.sh` having a `"project long"` case that passes unconditionally).
6. **Word boundary** includes digits and punctuation: `foo-bar` → `b` at index 4 gets +1.0 boundary bonus; `a_b` → `b` at index 2 gets +1.0; `alpha` → `A` at index 0 gets +1.0.
7. **Proximity cap**: none; the `SQRT_TABLE` is only a speed optimization for `gap < 64`, with identical fallback formula for larger gaps.
8. **Density and length multiplier bounds**: `density <= 1` always (matched positions are distinct and increasing, so `p_{q-1} + 1 >= q`); `length_penalty < 1` for `N > 0`.
9. **Missing `base_score`** defaults to `0.0`; an explicit `0.0` is preserved (Ruby `0.0` is truthy). Missing `text` would raise in Ruby (caller always provides it).
10. **Limit** applied after sorting; `limit(n)` with `n >= results.len()` returns all; `n = 0` returns empty.
11. **NaN / non-finite base_score**: `sort_by! { -score }` raises on NaN comparisons in Ruby; Rust `total_cmp` gives a deterministic order. Out of normal scope.
12. **Date-prefix highlighting asymmetry**: a query matching date digits (positions 0..9) affects the score but produces no visible highlight on those digits. Only position 10 (the hyphen after `YYYY-MM-DD`) is highlighted specially. A date-prefixed basename with nothing after the 11-char prefix (e.g. `"2025-11-29-"`) falls into Case B (no highlight offset split).
13. **Tie ordering** has no specified secondary key; stability differs between MRI's `sort_by!` and Rust's stable `sort_by`.

## 10. Relation to `try-rs/src/fuzzy.rs`

The existing Rust file already implements §3–§5 (scoring, sorting, positions) with `Entry { text, base_score }`, `Match { text, positions, score }`, `is_word_boundary` = `!c.is_ascii_alphanumeric()`, `to_lowercase()`, `chars().count()` for length penalty, and stable descending `sort_by`. Its exact formula matches `lib/fuzzy.rb` (verified by replica against Ruby over 60 random ASCII/Unicode entries × 9 queries). Missing for full parity: `.limit(n)`, `base_score` construction (§2), entry filtering from `load_all_tries` (§1), and highlight position rendering (§6).

## 11. Discrepancies between `spec/fuzzy_matching.md` and `lib/fuzzy.rb`

Do **not** port the markdown pseudo-code verbatim:

1. **Multiplier order**: spec says `final = (fuzzy_score * density * length) + date_bonus + recency_bonus` ("applied only to the fuzzy match score"). Implementation accumulates `base_score` (= date_bonus + recency_bonus) first, adds all character bonuses, and then multiplies the **total** by density and length penalty. So the contextual bonuses are also multiplied. This explains why spec Example 1 predicts ≈5.0 while the implementation yields ≈0.9277 for the same input.
2. **Spec Example 2** claims matches at positions `[7, 8, 10]` for `"pro"` in `"my-old-project"`; actual positions are `[7, 8, 9]` (`p`, `r`, `o` consecutive in `"project"`).
3. **Spec filtering claim** "entries with score = 0 are hidden": the implementation filters on `calculate_match` returning `None` (missing query char), not `score == 0`.
4. **Token rendering**: spec markdown/`spec/token_system.md` describe `{b}`/`{/b}` string tokens; the implementation returns integer `positions` and renders ANSI via `try.rb#highlight_with_positions` + `Tui::Text.highlight`. Output is equivalent for matched runs, with the extra date-prefix handling in §6.
5. **Pseudo-code word boundary** `/[a-zA-Z0-9]/` on original text vs `/[^a-z0-9]/` on lowercased text: equivalent for ASCII and non-ASCII letters/digits in practice (both treat non-ASCII as boundaries).
6. **Pseudo-code matching loop** walks text and consumes query char-by-char; `lib/fuzzy.rb` searches forward for each query char from `found + 1`. Both are the same greedy earliest subsequence, yielding identical `positions`.
