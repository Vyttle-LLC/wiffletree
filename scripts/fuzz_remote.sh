#!/bin/bash
# Runs the remote fuzz targets for longer than CI does, at low priority:
#   scripts/fuzz_remote.sh [seconds per target] [targets at once] [filter]
# The filter is part of a target's name: `open_` for those before authentication, `paired_` for
# those after it. Logs go to target/fuzz-logs. On macOS each target runs in a sandbox that lets it
# write only temporary files, reach only this Mac and use no Keychain.
set -euo pipefail
cd "$(dirname "$0")/.."
seconds="${1:-1800}" at_once="${2:-4}" filter="${3:-open_}"
logs="$PWD/target/fuzz-logs"
mkdir -p "$logs"

nice -n 15 cargo build --locked --profile fuzz --jobs "$at_once" -p workspace-host --test fuzz_remote
binary="$(cargo test --locked --profile fuzz -p workspace-host --test fuzz_remote --no-run --message-format json 2>/dev/null |
  sed -n 's/.*"name":"fuzz_remote".*"executable":"\([^"]*\)".*/\1/p')"

# A copy, so a build meanwhile does not replace what a long run is running.
cp "$binary" "$logs/fuzz_remote"
run=(nice -n 15)
if command -v sandbox-exec >/dev/null; then
  temporary="$(cd "${TMPDIR:-/tmp}" && pwd -P)"
  run+=(sandbox-exec -p "(version 1) (allow default)
    (deny file-write*)
    (allow file-write* (subpath \"$temporary\") (subpath \"/private/tmp\") (subpath \"/dev\"))
    (deny network-outbound)
    (allow network-outbound (remote ip \"localhost:*\") (remote unix-socket))
    (deny mach-lookup (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\"))")
fi
export WIFFLETREE_FUZZ_SECONDS="$seconds"
targets="$("$logs/fuzz_remote" --list 2>/dev/null | sed -n 's/: test$//p' | grep -E '::(open|paired)_' | grep -- "$filter")"
failed=0
echo "$targets" | xargs -P "$at_once" -I{} bash -c '
  log="$1/${2##*::}.log"; shift
  target="$1"; shift
  "$@" "'"$logs"'/fuzz_remote" "$target" --exact --nocapture >"$log" 2>&1
' fuzz "$logs" {} "${run[@]}" || failed=1
for target in $targets; do
  grep -aE "(fuzz .* executions in|failed after .* executions)" "$logs/${target##*::}.log" |
    sed 's/.*fuzz /fuzz /' || {
      echo "$target ended early"
      grep -a "replay with WIFFLETREE_FUZZ_SEED" "$logs/${target##*::}.log" || echo "see its log"
      failed=1
    }
done
exit "$failed"
