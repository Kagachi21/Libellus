# fetch-pdfium.sh — download the pinned pdfium build for this machine into
# vendor/pdfium/<platform>/ beside the Libellus executable (ADR-14).
#
# Usage:
#   sh native/scripts/fetch-pdfium.sh [--url <url>] [--dest <dir>] [--platform <tag>]
#
# Pinned release: bblanchon/pdfium-binaries tag chromium/8206
# (PDFium 161.0.8206.0); the URLs are recorded in native/THIRD-PARTY.md.
# No download can be confirmed from the repository, so --url (or
# LIBELLUS_PDFIUM_URL) overrides the asset URL and --platform overrides the
# detected platform tag.
#
# --dest is the directory the executable lives in; the library lands in
# <dest>/vendor/pdfium/<platform>/. Without --dest the script uses
# native/target/release, then native/target/debug when an executable is there,
# and otherwise the current directory.
set -eu

PINNED_TAG="chromium/8206"
PINNED_TAG_URL="chromium%2F8206"

usage() {
    cat <<'EOF'
Usage: sh native/scripts/fetch-pdfium.sh [--url <url>] [--dest <dir>] [--platform <tag>]

Downloads the pinned pdfium build and installs the library in
<dest>/vendor/pdfium/<platform>/ beside the executable, the one directory
ADR-14 searches.

  --url <url>       Download this URL instead of the pinned release asset.
                    LIBELLUS_PDFIUM_URL does the same when the flag is absent.
  --dest <dir>      The directory that holds the Libellus executable.
  --platform <tag>  One of linux-x64, linux-arm64, mac-x64, mac-arm64.
  -h, --help        Print this text.
EOF
}

url=""
dest=""
platform=""

while [ $# -gt 0 ]; do
    case "$1" in
        --url)
            [ $# -ge 2 ] || { echo "fetch-pdfium: --url needs a value" >&2; exit 64; }
            url="$2"
            shift 2
            ;;
        --dest)
            [ $# -ge 2 ] || { echo "fetch-pdfium: --dest needs a value" >&2; exit 64; }
            dest="$2"
            shift 2
            ;;
        --platform)
            [ $# -ge 2 ] || { echo "fetch-pdfium: --platform needs a value" >&2; exit 64; }
            platform="$2"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "fetch-pdfium: unknown argument $1" >&2
            usage >&2
            exit 64
            ;;
    esac
done

os=$(uname -s)
arch=$(uname -m)
if [ -z "$platform" ]; then
    case "$os:$arch" in
        Linux:x86_64|Linux:amd64) platform="linux-x64" ;;
        Linux:aarch64|Linux:arm64) platform="linux-arm64" ;;
        Darwin:arm64|Darwin:aarch64) platform="mac-arm64" ;;
        Darwin:x86_64) platform="mac-x64" ;;
        *)
            echo "fetch-pdfium: no pinned pdfium asset for $os/$arch; pass --platform <tag> or --url <url>." >&2
            exit 1
            ;;
    esac
fi

case "$platform" in
    linux-x64|linux-arm64) lib_name="libpdfium.so" ;;
    mac-x64|mac-arm64) lib_name="libpdfium.dylib" ;;
    *)
        echo "fetch-pdfium: $platform is not a platform tag this script knows; pass --url and place the library by hand." >&2
        exit 1
        ;;
esac

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
native_dir=$(CDPATH= cd -- "$script_dir/.." && pwd)

if [ -z "$dest" ]; then
    if [ -x "$native_dir/target/release/libellus-app" ]; then
        dest="$native_dir/target/release"
    elif [ -x "$native_dir/target/debug/libellus-app" ]; then
        dest="$native_dir/target/debug"
    else
        dest="$(pwd)"
    fi
fi
target_dir="$dest/vendor/pdfium/$platform"

if [ -z "$url" ]; then
    if [ -n "${LIBELLUS_PDFIUM_URL:-}" ]; then
        url="$LIBELLUS_PDFIUM_URL"
    else
        url="https://github.com/bblanchon/pdfium-binaries/releases/download/${PINNED_TAG_URL}/pdfium-${platform}.tgz"
    fi
fi

tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/libellus-pdfium.XXXXXX")
cleanup() {
    rm -rf "$tmp_dir"
}
trap cleanup EXIT HUP INT TERM

archive="$tmp_dir/pdfium.tgz"
echo "fetch-pdfium: downloading $url"
if command -v curl >/dev/null 2>&1; then
    if ! curl --fail --location --silent --show-error --output "$archive" "$url"; then
        echo "fetch-pdfium: download failed for $url; nothing was installed." >&2
        exit 1
    fi
elif command -v wget >/dev/null 2>&1; then
    if ! wget --quiet --output-document="$archive" "$url"; then
        echo "fetch-pdfium: download failed for $url; nothing was installed." >&2
        exit 1
    fi
else
    echo "fetch-pdfium: neither curl nor wget is available, so nothing was downloaded." >&2
    exit 1
fi

if [ ! -s "$archive" ]; then
    echo "fetch-pdfium: the download was empty; nothing was installed." >&2
    exit 1
fi

extract_dir="$tmp_dir/extract"
mkdir -p "$extract_dir"
if ! tar -xzf "$archive" -C "$extract_dir"; then
    echo "fetch-pdfium: the downloaded archive could not be unpacked; nothing was installed." >&2
    exit 1
fi

found=$(find "$extract_dir" -type f -name "$lib_name" | head -n 1)
if [ -z "$found" ]; then
    echo "fetch-pdfium: $lib_name was not in the archive; nothing was installed." >&2
    exit 1
fi

mkdir -p "$target_dir"
staging="$target_dir/.$lib_name.partial"
if ! cp "$found" "$staging"; then
    rm -f "$staging"
    echo "fetch-pdfium: could not write $staging; nothing was installed." >&2
    exit 1
fi
mv -f "$staging" "$target_dir/$lib_name"

echo "fetch-pdfium: installed $target_dir/$lib_name (pinned $PINNED_TAG)"
echo "fetch-pdfium: restart Libellus; it searches vendor/pdfium/$platform/ beside the executable first."
