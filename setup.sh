#!/usr/bin/env bash
set -euo pipefail

fail() {
    printf 'Kov setup: %s\n' "$*" >&2
    exit 1
}

usage() {
    cat <<'EOF'
Usage: bash setup.sh {claude|codex|agy|pi|--bin-only}

Environment overrides:
  KOV_RELEASE     Release tag to install (default: v0.4.2-rc.1)
  KOV_MIRROR_URL  Base URL of an internal CDN/mirror serving release artifacts directly
  KOV_BIN_DIR     Destination directory for the kov binary (default: ~/.local/bin)
EOF
}

case "${1:-}" in
    claude|codex|agy|pi) host="$1" ;;
    --bin-only|none) host="none" ;;
    -h|--help) usage; exit 0 ;;
    *) fail 'Choose one target: claude, codex, agy, pi, or --bin-only.' ;;
esac
[[ $# -eq 1 ]] || fail 'Pass exactly one argument.'

case "$(uname -s)/$(uname -m)" in
    Darwin/arm64) platform=macos-arm64 ;;
    Darwin/x86_64) platform=macos-x86_64 ;;
    Linux/x86_64) platform=linux-x86_64 ;;
    *) fail 'Pre-built binaries are available for macOS (ARM64/x86_64) and Linux x86-64. See README.md to build from source.' ;;
esac

command -v curl >/dev/null || fail 'Install curl to download Kov release artifacts.'

repo=github.com/niko0xdev/kov
release="${KOV_RELEASE:-v0.4.2-rc.1}"
if [[ -n "${KOV_MIRROR_URL:-}" ]]; then
    release_url="${KOV_MIRROR_URL%/}"
else
    release_url="https://$repo/releases/download/$release"
fi

if [[ "$release_url" == https://* ]]; then
    curl_proto=(--proto '=https' --proto-redir '=https')
else
    curl_proto=(--proto '=http,https')
fi
curl_opts=(-fsSL --retry 4 --retry-delay 2 --retry-connrefused --connect-timeout 10 --max-time 60 "${curl_proto[@]}")

asset="kov-$platform"
work_dir=$(mktemp -d)
staged=
cleanup() {
    rm -rf -- "$work_dir"
    if [[ -n "$staged" ]]; then
        rm -f -- "$staged"
    fi
}
trap cleanup EXIT

if ! curl "${curl_opts[@]}" "$release_url/$asset" -o "$work_dir/$asset" ||
    ! curl "${curl_opts[@]}" "$release_url/$asset.sha256" -o "$work_dir/$asset.sha256"; then
    fail "Could not download release files for $asset from $release_url."
fi

# Verify SHA-256 checksum strictly before making the binary executable.
if ! IFS=' ' read -r checksum file_name < "$work_dir/$asset.sha256" ||
    [[ ! "$checksum" =~ ^[[:xdigit:]]{64}$ || "$file_name" != "$asset" ]]; then
    fail 'Invalid checksum file.'
fi
if command -v sha256sum >/dev/null; then
    actual=$(sha256sum < "$work_dir/$asset")
else
    actual=$(shasum -a 256 < "$work_dir/$asset")
fi
[[ "${actual%% *}" == "$checksum" ]] || fail 'Downloaded binary failed SHA-256 checksum verification.'

bin_dir="${KOV_BIN_DIR:-$HOME/.local/bin}"
mkdir -p -- "$bin_dir"
[[ ! -d "$bin_dir/kov" ]] || fail "Install path is a directory: $bin_dir/kov"
staged=$(mktemp "$bin_dir/.kov.XXXXXX")
install -m 755 -- "$work_dir/$asset" "$staged"
if [[ "$host" != "none" ]]; then
    "$staged" setup "$host" --human
fi
mv -f -- "$staged" "$bin_dir/kov"
staged=
printf 'Installed %s at %s from %s.\n' "$("$bin_dir/kov" --version)" "$bin_dir/kov" "$release_url"

case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) printf 'To use kov by name, add this directory to PATH: %s\n' "$bin_dir" ;;
esac
