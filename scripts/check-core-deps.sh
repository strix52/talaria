#!/usr/bin/env bash
# Keep the dependency direction of the core workspace.
#
# A core crate depends only on siblings in core/.
#
# Run from anywhere; exits non-zero naming every violation.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
failures=0

for manifest in "$root"/core/*/Cargo.toml; do
  crate="$(basename "$(dirname "$manifest")")"

  while IFS= read -r dep_path; do
    case "$dep_path" in
      ../*/*|/*|*apps/*|*bridge/*|*tools/perf*)
        echo "error: core/$crate depends on '$dep_path', which is outside core/"
        failures=$((failures + 1))
        ;;
      ../*) ;;
      *)
        echo "error: core/$crate has an unexpected path dependency '$dep_path'"
        failures=$((failures + 1))
        ;;
    esac
    # One pattern per quote style, so an apostrophe inside a double-quoted
    # path cannot end the value early and smuggle the rest past the case.
    #
    # awk first keeps only dependency tables: a `[[bin]]` path names a source
    # file, not a crate, and reading it as one failed the whole check.
  done < <(awk '/^[[:space:]]*\[/ { deps = ($0 ~ /dependencies/); next } deps' "$manifest" \
    | grep -oE "path[[:space:]]*=[[:space:]]*(\"[^\"]*\"|'[^']*')" \
    | sed -E "s/path[[:space:]]*=[[:space:]]*.//; s/.$//")

done

if [ "$failures" -ne 0 ]; then
  echo
  echo "$failures violation(s). See the header of $0 for why these rules exist."
  exit 1
fi

echo "core dependency direction ok ($(ls "$root"/core/*/Cargo.toml | wc -l | tr -d ' ') crates checked)"
