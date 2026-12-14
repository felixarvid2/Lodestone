#!/usr/bin/env bash
# Rejects an agent change that touches protected paths or weakens the test suite.
# Runs in the publish job on a fresh checkout of main with the patch applied (no agent code runs
# there), and in the fix job before Claude or any build sees the patch: tool configuration that
# Claude Code or Cargo would load (.claude/, .mcp.json, CLAUDE.md, AGENTS.md, .cargo/) is
# protected at any depth. Usage: guard.sh <base-sha>
set -euo pipefail
base="$1"
fail=0
reject() {
  echo "REJECTED: $*"
  fail=1
}

if git diff --cached --quiet "$base"; then
  reject "the change is empty"
fi

# Check both paths of a rename, including names Git would normally quote.
while IFS= read -r -d '' f; do
  case "$f" in
    .github/* | deny.toml | rust-toolchain.toml | LICENSE* | CLAUDE.md | AGENTS.md | \
      */CLAUDE.md | */AGENTS.md | .claude/* | */.claude/* | .mcp.json | */.mcp.json | \
      .cargo/* | */.cargo/* | \
      docs/agent/PAUSED | tests/reftests/*.png | crates/lode-html/tests/html5lib/*.dat | \
      tests/wpt/css/* | tests/wpt/fonts/* | tests/wpt/manifest.txt | tests/wpt/COMMIT)
      reject "protected path changed: $f"
      ;;
  esac
done < <(git diff --cached --no-renames --name-only -z "$base")

# Size cap (Cargo.lock excluded).
lines="$(git diff --cached --numstat "$base" -- . ':(exclude)Cargo.lock' | awk '{a+=$1; d+=$2} END {print a+d+0}')"
if [ "$lines" -gt 4000 ]; then
  reject "diff too large: $lines changed lines (cap 4000)"
fi

if git diff --cached --numstat "$base" -- . ':(exclude)Cargo.lock' | grep -E '^-\s+-\s' >/dev/null; then
  reject "binary file added or changed"
fi

count_tests() {
  git grep -h -E '^\s*#\[test\]' "$1" -- '*.rs' | wc -l
}
before="$(count_tests "$base")"
after="$(git grep --cached -h -E '^\s*#\[test\]' -- '*.rs' | wc -l)"
if [ "$after" -lt "$before" ]; then
  reject "number of #[test] functions dropped from $before to $after"
fi

if git diff --cached "$base" -- '*.rs' | grep -E '^\+.*#\[ignore' >/dev/null; then
  reject "#[ignore] added"
fi

baseline() {
  sed -nE 's/^const BASELINE: usize = ([0-9_]+);/\1/p' | tr -d _
}
b0="$(git show "$base:crates/lode-html/tests/conformance.rs" | baseline)"
b1="$(git show ":crates/lode-html/tests/conformance.rs" | baseline)"
if ! [[ "$b1" =~ ^[0-9]+$ ]] || [ "$b1" -lt "$b0" ]; then
  reject "conformance BASELINE lowered or removed ($b0 -> ${b1:-none})"
fi

# The Rust harness checks the list in the patch. Compare it with the base as
# well so a newly passing case cannot hide the loss of a previously passing one.
wpt=crates/lodestone/tests/wpt_css.rs
w0="$(git show "$base:$wpt" | baseline)"
w1="$(git show ":$wpt" | baseline)"
if ! [[ "$w1" =~ ^[0-9]+$ ]] || [ "$w1" -lt "$w0" ]; then
  reject "WPT CSS BASELINE lowered or removed ($w0 -> ${w1:-none})"
fi

if ! python3 -I - "$base" <<'PY'
import subprocess
import sys

def passes(rev):
    data = subprocess.check_output(["git", "show", rev + ":tests/wpt/expected-pass.txt"],
                                   encoding="utf-8")
    return {entry for line in data.splitlines() if (entry := line.strip()) and not entry.startswith("#")}

lost = passes(sys.argv[1]) - passes("")
if lost:
    print(f"Removed {len(lost)} WPT passes, including {min(lost)}")
    sys.exit(1)
PY
then
  reject "WPT CSS pass list must retain every previously passing case"
fi

if ! git show ":Cargo.toml" | grep -E '^unsafe_code = "forbid"' >/dev/null; then
  reject 'unsafe_code = "forbid" removed from the workspace lints'
fi

if git diff --cached "$base" -- '*.rs' | grep -E '^\+.*\b(todo|unimplemented)!\(' >/dev/null; then
  reject "todo!() or unimplemented!() added"
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "guard: ok ($lines changed lines, tests $before -> $after, BASELINE $b0 -> $b1, WPT $w0 -> $w1)"
