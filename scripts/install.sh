#!/bin/sh
# Installs true-code on macOS and Linux in one command:
#
#   curl -fsSL https://raw.githubusercontent.com/philppplik/true-code/main/scripts/install.sh | sh
#
# Downloads the newest release binary for this platform, verifies its SHA-256
# against the release's SHA256SUMS.txt and installs `truecode` (plus a
# `true-code` link) to ~/.local/bin. Nothing is installed on a checksum mismatch.
set -eu

REPO="philppplik/true-code"
BASE="https://github.com/$REPO/releases/latest/download"

os=$(uname -s)
case "$os" in
    Linux*) os=linux ;;
    Darwin*) os=macos ;;
    *) echo "Unsupported operating system: $os (true-code ships prebuilt binaries for Windows, macOS and Linux)" >&2; exit 1 ;;
esac

arch=$(uname -m)
case "$arch" in
    x86_64|amd64) arch=x64 ;;
    aarch64|arm64) arch=arm64 ;;
    *) echo "Unsupported architecture: $arch" >&2; exit 1 ;;
esac

asset="truecode-$os-$arch"
tmp=$(mktemp -d 2>/dev/null || mktemp -d -t truecode)
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Downloading $asset..."
curl -fsSL "$BASE/SHA256SUMS.txt" -o "$tmp/SHA256SUMS.txt"
curl -fsSL "$BASE/$asset" -o "$tmp/$asset"

expected=$(awk -v a="$asset" '$2 == a || $2 == "*" a { print $1; exit }' "$tmp/SHA256SUMS.txt")
if [ -z "$expected" ]; then
    echo "SHA256SUMS.txt does not list $asset - refusing to install an unverified file." >&2
    exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$asset" | awk '{ print $1 }')
else
    actual=$(shasum -a 256 "$tmp/$asset" | awk '{ print $1 }')
fi

if [ "$actual" != "$expected" ]; then
    echo "Checksum mismatch for $asset (expected $expected, got $actual). Nothing was installed." >&2
    exit 1
fi
echo "Checksum verified."

dest="${TRUECODE_INSTALL_DIR:-$HOME/.local/bin}"
mkdir -p "$dest"
chmod 755 "$tmp/$asset"
mv -f "$tmp/$asset" "$dest/truecode"
ln -sf truecode "$dest/true-code"

case ":$PATH:" in
    *":$dest:"*) ;;
    *) echo "Add $dest to your PATH:  export PATH=\"$dest:\$PATH\"" ;;
esac

"$dest/truecode" --version
echo ""
echo "Installed to $dest/truecode"
echo "Next: run 'truecode doctor'."
