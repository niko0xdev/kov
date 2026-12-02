#!/usr/bin/env bash
set -euo pipefail

# Sync and checksum-verify a tagged Kov release into a local directory
# suitable for hosting on an internal HTTP/CDN/S3/Artifactory mirror
# for 10,000+ concurrent user installs without GitHub egress throttling.

usage() {
    cat <<'EOF'
Usage: bash scripts/mirror-release.sh [--release TAG] [--out DIR] [--source-url URL]
EOF
}

release="${KOV_RELEASE:-v0.4.2-rc.1}"
out_dir="dist/mirror"
source_url=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --release) release="${2:?missing release tag}"; shift 2 ;;
        --out) out_dir="${2:?missing out dir}"; shift 2 ;;
        --source-url) source_url="${2:?missing source url}"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) printf 'Unknown argument: %s\n' "$1" >&2; exit 1 ;;
    esac
done

base_url="${source_url:-https://github.com/niko0xdev/kov/releases/download/$release}"
curl_opts=(-fsSL --retry 4 --retry-delay 2 --retry-connrefused --connect-timeout 10 --max-time 60)

mkdir -p -- "$out_dir"
curl "${curl_opts[@]}" "$base_url/SHA256SUMS.txt" -o "$out_dir/SHA256SUMS.txt"

while IFS=' ' read -r expected_hash file_name; do
    [[ -n "${expected_hash:-}" && -n "${file_name:-}" ]] || continue
    file_name="${file_name#\*}"
    curl "${curl_opts[@]}" "$base_url/$file_name" -o "$out_dir/$file_name"
    if [[ -f "$out_dir/$file_name.sha256" ]]; then
        :
    elif curl -fsSL "$base_url/$file_name.sha256" -o "$out_dir/$file_name.sha256" 2>/dev/null; then
        :
    fi
done < "$out_dir/SHA256SUMS.txt"

(
    cd "$out_dir"
    if command -v sha256sum >/dev/null; then
        sha256sum -c SHA256SUMS.txt
    else
        shasum -a 256 -c SHA256SUMS.txt
    fi
)

printf 'Verified and mirrored %s into %s\n' "$release" "$out_dir"
