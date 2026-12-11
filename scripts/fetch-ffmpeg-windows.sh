#!/usr/bin/env bash
# Fetch the pinned FFmpeg Windows build (static, GPL v3, from gyan.dev via its
# GitHub release mirror), verify its SHA-256 (fail closed), and place:
#   src-tauri/binaries/{ffmpeg,ffprobe}-x86_64-pc-windows-msvc.exe  (Tauri externalBin)
#   src-tauri/binaries/FFMPEG-{LICENSE,SOURCE,BUILD}.txt            (bundled notices)
#   target/ffmpeg-cache/ffmpeg-<ver>/bin/{ffmpeg,ffprobe}.exe        (for PATH in tests)
# Run from Git Bash on Windows or any POSIX shell. Needs curl, sha256sum, unzip or 7z.
set -euo pipefail

VERSION="9.1"
SHA256="b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd"
URL="https://github.com/GyanD/codexffmpeg/releases/download/${VERSION}/ffmpeg-${VERSION}-essentials_build.zip"
TRIPLE="x86_64-pc-windows-msvc"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cache="${FANOUT_FFMPEG_CACHE:-$root/target/ffmpeg-cache}"
zip="$cache/ffmpeg-${VERSION}-essentials_build.zip"
tools="$cache/ffmpeg-${VERSION}/bin"
out="$root/src-tauri/binaries"
dir="ffmpeg-${VERSION}-essentials_build"

verify() { echo "$SHA256  $zip" | sha256sum -c --quiet - >/dev/null 2>&1; }

mkdir -p "$cache" "$tools" "$out"
if [[ ! -f "$zip" ]] || ! verify; then
  echo "Downloading FFmpeg ${VERSION}..."
  curl -fsSL --retry 3 -o "$zip.part" "$URL"
  mv -f "$zip.part" "$zip"
fi
if ! echo "$SHA256  $zip" | sha256sum -c --quiet -; then
  rm -f "$zip"
  echo "FFmpeg download failed its SHA-256 check; refusing to use it." >&2
  exit 1
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
members=("$dir/bin/ffmpeg.exe" "$dir/bin/ffprobe.exe" "$dir/LICENSE" "$dir/README.txt")
if command -v unzip >/dev/null 2>&1; then
  unzip -q -o "$zip" "${members[@]}" -d "$tmp"
else
  7z x -y -bd -o"$tmp" "$zip" "${members[@]}" >/dev/null
fi

cp -f "$tmp/$dir/bin/ffmpeg.exe" "$tmp/$dir/bin/ffprobe.exe" "$tools/"
cp -f "$tmp/$dir/bin/ffmpeg.exe" "$out/ffmpeg-$TRIPLE.exe"
cp -f "$tmp/$dir/bin/ffprobe.exe" "$out/ffprobe-$TRIPLE.exe"
cp -f "$tmp/$dir/LICENSE" "$out/FFMPEG-LICENSE.txt"
cp -f "$tmp/$dir/README.txt" "$out/FFMPEG-BUILD.txt"
commit="$(sed -n 's#^Source Code: *##p' "$tmp/$dir/README.txt" | tr -d '\r' | head -n1)"
cat > "$out/FFMPEG-SOURCE.txt" <<NOTE
Fanout bundles ffmpeg.exe and ffprobe.exe from the FFmpeg ${VERSION} "essentials"
static Windows build published by gyan.dev (https://www.gyan.dev/ffmpeg/builds/),
licensed under the GNU General Public License version 3 (see FFMPEG-LICENSE.txt).
The build configuration and the libraries it includes are listed in FFMPEG-BUILD.txt.

FFmpeg source code for this build: ${commit:-https://github.com/FFmpeg/FFmpeg}
Release archive: ${URL}
SHA-256 of that archive: ${SHA256}

Written offer: for at least three years from the date you received this copy of
Fanout, the Fanout maintainers will provide the complete corresponding source
code of the bundled FFmpeg build on request through the project's issue tracker.
NOTE

if [[ -n "${GITHUB_PATH:-}" ]]; then
  if command -v cygpath >/dev/null 2>&1; then cygpath -w "$tools"; else echo "$tools"; fi >> "$GITHUB_PATH"
fi
echo "FFmpeg ${VERSION} ready: $out (sidecars), $tools (PATH)"
