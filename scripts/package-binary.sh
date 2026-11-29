#!/usr/bin/env bash
set -euo pipefail

case "$(uname -s)/$(uname -m)" in
    Darwin/arm64) platform=macos-arm64 ;;
    Linux/x86_64) platform=linux-x86_64 ;;
    *) printf 'Kov packaging supports macOS ARM64 and Linux x86-64.\n' >&2; exit 1 ;;
esac

cd "$(dirname "$0")/.."
output_dir="${1:-dist}"
build_dir="${CARGO_TARGET_DIR:-target}"
export CARGO_TARGET_DIR="$build_dir"
cargo build --release --locked --bin kov
mkdir -p -- "$output_dir"
install -m 755 -- "$build_dir/release/kov" "$output_dir/kov-$platform"
(
    cd "$output_dir"
    asset="kov-$platform"
    if command -v sha256sum >/dev/null; then
        sha256sum "$asset" > "$asset.sha256"
    else
        shasum -a 256 "$asset" > "$asset.sha256"
    fi
)
