#!/usr/bin/env bash
# Run only against a dedicated private repo owned by the active gh account.
set -euo pipefail
cd "$(dirname "$0")/../.."
repo="$(gh api --hostname github.com user --jq .login)/RunnerDeck-Live-Test"
node --version
npm --version
work=$(mktemp -d "${TMPDIR:-/tmp}/runnerdeck-live.XXXXXXXX")
work=$(cd "$work" && pwd -P)
echo "Isolated test folder: $work"
cargo test --manifest-path src-tauri/Cargo.toml --locked --no-run --message-format=json > "$work/build.jsonl"
binary=$(python3 -c 'import json,sys
print(next(d["executable"] for d in map(json.loads,sys.stdin) if d.get("executable") and d["profile"]["test"] and d["target"]["name"]=="runnerdeck"))' < "$work/build.jsonl")
test_name=pause::live::github_continuity
"$binary" --ignored --exact "$test_name" --list | grep -Fx "$test_name: test"
tools="$(dirname "$(rustup which cargo)"):$(dirname "$(command -v node)"):/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
for mode in once ephemeral; do
    dir="$work/$mode"
    mkdir -p "$dir/tmp" "$dir/.local/bin"
    ln -s "$(command -v node)" "$dir/.local/bin/node"
    ln -s "$(command -v npm)" "$dir/.local/bin/npm"
    printf 'export PATH="$HOME/.local/bin:$PATH"\n' > "$dir/path.sh"
    # Pass the test credential only to the harness via stdin. Neither the
    # listener nor its jobs inherit it or the developer's GitHub environment.
    (
      cd "$dir"
      gh auth token -h github.com | env -i BASH_ENV="$dir/path.sh" HOME="$dir" TMPDIR="$dir/tmp/" \
        USER="$(whoami)" LANG=en_US.UTF-8 PATH="$tools" RUNNERDECK_TEST_REPO="$repo" RUNNERDECK_LIVE_MODE="$mode" \
        "$binary" --ignored --exact "$test_name" --nocapture
    )
done
rm -r -- "$work"
