#!/usr/bin/env bash
# Flutter for the CI jobs (.github/workflows): the stable archive of FLUTTER_VERSION for the system
# of the runner, checked against its SHA-256 before it is unpacked, into ~/flutter-sdk (the Linux
# jobs cache that folder, so a cached SDK is used as it is). Only actions of GitHub itself run
# here, so no third-party setup action: the archive comes from the official storage of the Flutter
# releases (https://docs.flutter.dev/install/archive).
#
#   Linux x64     FLUTTER_SHA256           releases_linux.json
#   macOS arm64   FLUTTER_SHA256_MACOS     releases_macos.json
#   Windows x64   FLUTTER_SHA256_WINDOWS   releases_windows.json (runs in Git Bash)
#
# Only for a CI runner: it replaces ~/flutter-sdk, which on a computer of a developer may be the
# SDK they work with. Without the variable CI, which GitHub sets, it changes nothing.
set -euo pipefail
if [[ -z "${CI:-}" ]]; then
  echo "install-flutter.sh is for a CI runner only: it replaces ~/flutter-sdk. Nothing was changed." >&2
  echo "On your own computer install Flutter by https://docs.flutter.dev/install" >&2
  exit 1
fi
: "${FLUTTER_VERSION:?}" "${GITHUB_PATH:?}"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    file="linux/flutter_linux_${FLUTTER_VERSION}-stable.tar.xz"
    sum="${FLUTTER_SHA256:?}"
    ;;
  Darwin-arm64)
    file="macos/flutter_macos_arm64_${FLUTTER_VERSION}-stable.zip"
    sum="${FLUTTER_SHA256_MACOS:?}"
    ;;
  MINGW*-x86_64 | MSYS*-x86_64)
    file="windows/flutter_windows_${FLUTTER_VERSION}-stable.zip"
    sum="${FLUTTER_SHA256_WINDOWS:?}"
    ;;
  *)
    echo "no pinned Flutter archive for $(uname -sm)" >&2
    exit 1
    ;;
esac

# macOS has shasum, the others sha256sum
sha256_check() {
  if command -v sha256sum >/dev/null; then sha256sum -c -; else shasum -a 256 -c -; fi
}

# Git Bash of the Windows runner has no unzip; the tar of Windows itself (bsdtar) reads zip, the tar
# of Git Bash (GNU) does not
unpack_zip() {
  if command -v cygpath >/dev/null; then
    "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -xf "$(cygpath -w "$1")" -C "$(cygpath -w "$2")"
  else
    unzip -q "$1" -d "$2"
  fi
}

sdk="$HOME/flutter-sdk/flutter"
mark="$HOME/flutter-sdk/.archive-sha256"  # which archive the cached SDK came from
if [[ ! -x "$sdk/bin/flutter" ]] || [[ "$(cat "$mark" 2>/dev/null)" != "$sum" ]]; then
  archive="$HOME/${file##*/}"
  curl -fsSL --retry 3 -o "$archive" \
    "https://storage.googleapis.com/flutter_infra_release/releases/stable/$file"
  echo "$sum  $archive" | sha256_check
  rm -rf "$HOME/flutter-sdk"
  mkdir -p "$HOME/flutter-sdk"
  case "$archive" in
    *.tar.xz) tar -xJf "$archive" -C "$HOME/flutter-sdk" ;;
    *.zip) unpack_zip "$archive" "$HOME/flutter-sdk" ;;
  esac
  rm -f "$archive"
  echo "$sum" > "$mark"
fi
# GITHUB_PATH of Windows takes Windows paths
bin="$sdk/bin"
if command -v cygpath >/dev/null; then bin="$(cygpath -w "$bin")"; fi
echo "$bin" >> "$GITHUB_PATH"
export PATH="$sdk/bin:$PATH"
flutter config --no-analytics >/dev/null
dart --disable-analytics >/dev/null
flutter --version
