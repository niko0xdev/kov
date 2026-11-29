#!/usr/bin/env bash
set -euo pipefail

fail() {
    printf 'Kov setup: %s\n' "$*" >&2
    exit 1
}

case "${1:-}" in
    claude|codex|agy) host="$1" ;;
    -h|--help) printf 'Usage: bash setup.sh {claude|codex|agy}\n'; exit 0 ;;
    *) fail 'Choose one host: claude, codex, or agy.' ;;
esac
[[ $# -eq 1 ]] || fail 'Pass only the host name.'

case "$(uname -s)/$(uname -m)" in
    Darwin/arm64) platform=macos-arm64 ;;
    Linux/x86_64) platform=linux-x86_64 ;;
    *) fail 'Pre-built binaries are available for macOS ARM64 and Linux x86-64. See the README to build from source.' ;;
esac

command -v gh >/dev/null || fail 'Install GitHub CLI (gh) and sign in to access this private repository.'
export GH_PROMPT_DISABLED=1

repo=github.com/niko0xdev/kov100x
if ! run_id=$(gh run list --repo "$repo" --workflow build-binaries.yml \
    --branch main --event push --status success --limit 1 --json databaseId --jq '.[0].databaseId // empty'); then
    fail 'Could not find a binary build. Check your GitHub CLI sign-in and repository access.'
fi
[[ "$run_id" =~ ^[0-9]+$ ]] || fail 'No successful main build is available yet.'

work_dir=$(mktemp -d)
staged=
cleanup() {
    rm -rf -- "$work_dir"
    if [[ -n "$staged" ]]; then
        rm -f -- "$staged"
    fi
}
trap cleanup EXIT
if ! gh run download "$run_id" --repo "$repo" --name "kov-$platform" --dir "$work_dir"; then
    fail "Could not download the binary from build $run_id. Check that its artefact is still available."
fi

# Check the recorded checksum against the expected file before executing it.
IFS=' ' read -r checksum file_name < "$work_dir/kov.sha256"
[[ "$checksum" =~ ^[[:xdigit:]]{64}$ && "$file_name" == kov ]] || fail 'Invalid checksum file.'
if command -v sha256sum >/dev/null; then
    actual=$(sha256sum < "$work_dir/kov")
else
    actual=$(shasum -a 256 < "$work_dir/kov")
fi
[[ "${actual%% *}" == "$checksum" ]] || fail 'The downloaded binary failed checksum verification.'

bin_dir="$HOME/.local/bin"
mkdir -p -- "$bin_dir"
[[ ! -d "$bin_dir/kov" ]] || fail "The install path is a directory: $bin_dir/kov"
staged=$(mktemp "$bin_dir/.kov.XXXXXX")
install -m 755 -- "$work_dir/kov" "$staged"
"$staged" setup "$host" --human
mv -f -- "$staged" "$bin_dir/kov"
staged=
printf 'Installed %s at %s from GitHub Actions build %s.\n' "$("$bin_dir/kov" --version)" "$bin_dir/kov" "$run_id"

case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) printf 'To use kov by name, add this directory to PATH: %s\n' "$bin_dir" ;;
esac
