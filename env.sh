# Sourced by build.sh and run.sh. Picks the Dart SDK and the rust_http native library.
#
#   DART_SDK       Dart SDK >= 3.14 (rust_http needs it). Default: .cache/dart-sdk,
#                  downloaded by build.sh if missing.
#   RUST_HTTP_LIB  prebuilt rust_http library the apps load at run time.
#                  Default: .cache/lib/librust_http.<so|dylib>, fetched by build.sh.
DART_VERSION=3.14.1
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
CACHE="$ROOT/.cache"

case "$(uname -s)" in
  Darwin) OS=macos; LIB_EXT=dylib ;;
  Linux)  OS=linux; LIB_EXT=so ;;
  *) echo "unsupported OS: $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  arm64|aarch64) ARCH=arm64 ;;
  x86_64|amd64)  ARCH=x64 ;;
  *) echo "unsupported CPU: $(uname -m)" >&2; exit 1 ;;
esac

export DART_SDK="${DART_SDK:-$CACHE/dart-sdk}"
DART="$DART_SDK/bin/dart"
export RUST_HTTP_LIB="${RUST_HTTP_LIB:-$CACHE/lib/librust_http.$LIB_EXT}"
