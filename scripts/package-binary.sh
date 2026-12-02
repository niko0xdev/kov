#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

output_dir="dist"
target=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --target)
            target="${2:?missing target triple}"
            shift 2
            ;;
        --out)
            output_dir="${2:?missing output directory}"
            shift 2
            ;;
        -*)
            printf 'Unknown flag: %s\n' "$1" >&2
            exit 1
            ;;
        *)
            output_dir="$1"
            shift
            ;;
    esac
done

platform_from_triple() {
    case "$1" in
        aarch64-apple-darwin) echo "macos-arm64" ;;
        x86_64-apple-darwin) echo "macos-x86_64" ;;
        x86_64-unknown-linux-gnu) echo "linux-x86_64" ;;
        x86_64-pc-windows-msvc) echo "windows-x86_64.exe" ;;
        *)
            printf 'Unsupported target triple: %s\n' "$1" >&2
            exit 1
            ;;
    esac
}

if [[ -n "$target" ]]; then
    platform=$(platform_from_triple "$target")
else
    case "$(uname -s)/$(uname -m)" in
        Darwin/arm64) platform=macos-arm64 ;;
        Darwin/x86_64) platform=macos-x86_64 ;;
        Linux/x86_64) platform=linux-x86_64 ;;
        *)
            printf 'Kov packaging supports macOS ARM64/x86_64 and Linux x86-64 (or pass --target).\n' >&2
            exit 1
            ;;
    esac
fi

build_dir="${CARGO_TARGET_DIR:-target}"
export CARGO_TARGET_DIR="$build_dir"

if [[ -n "$target" ]]; then
    cargo build --release --locked --bin kov --target "$target"
    src_bin="$build_dir/$target/release/kov"
    [[ -f "$src_bin.exe" ]] && src_bin="$src_bin.exe"
else
    cargo build --release --locked --bin kov
    src_bin="$build_dir/release/kov"
    [[ -f "$src_bin.exe" ]] && src_bin="$src_bin.exe"
fi

# Enforce NFR binary budget <= 20 MiB (20,971,520 bytes)
max_bytes=20971520
actual_bytes=$(wc -c < "$src_bin" | tr -d '[:space:]')
if (( actual_bytes > max_bytes )); then
    printf 'Binary size %s bytes exceeds 20 MiB budget (%s bytes).\n' "$actual_bytes" "$max_bytes" >&2
    exit 1
fi

mkdir -p -- "$output_dir"
asset="kov-$platform"
install -m 755 -- "$src_bin" "$output_dir/$asset"
install -m 755 -- "setup.sh" "$output_dir/setup.sh"

hash_cmd() {
    if command -v sha256sum >/dev/null; then
        sha256sum "$@"
    else
        shasum -a 256 "$@"
    fi
}

(
    cd "$output_dir"
    hash_cmd "$asset" > "$asset.sha256"
    hash_cmd "setup.sh" > "setup.sh.sha256"
    cat ./*.sha256 | sort -u -k2 > SHA256SUMS.txt
)

if command -v syft >/dev/null; then
    syft dir:. -o "cyclonedx-json=$output_dir/kov-sbom.cdx.json" -o "spdx-json=$output_dir/kov-sbom.spdx.json" >/dev/null
    (
        cd "$output_dir"
        hash_cmd "kov-sbom.cdx.json" > "kov-sbom.cdx.json.sha256"
        hash_cmd "kov-sbom.spdx.json" > "kov-sbom.spdx.json.sha256"
        cat ./*.sha256 | sort -u -k2 > SHA256SUMS.txt
    )
fi

printf 'Packaged %s (%s bytes) into %s/\n' "$asset" "$actual_bytes" "$output_dir"
