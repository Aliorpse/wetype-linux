#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

PREFIX="${PREFIX:-/usr/local}"
DESTDIR="${DESTDIR:-}"
IBUS_COMPONENT_DIR="${IBUS_COMPONENT_DIR:-/usr/share/ibus/component}"

ENGINE_DLLS=(
    "libwxhld.dll"
    "ime_net.dll"
    "tensorflowlite_c.dll"
    "wcwss.dll"
    "XNet.dll"
)

usage() {
    cat <<'EOF'
Usage: ./scripts/install.sh [OPTIONS]

Install pre-built wetype-linux artifacts (backend, WeType engine assets, and
IBus frontend). Build with cargo as a normal user before running this script.

Options:
  --prefix <dir>              Install prefix (default: /usr/local, or $PREFIX)
  --destdir <dir>             Staging root for packaging (default: empty, or $DESTDIR)
  --ibus-component-dir <dir>  IBus component XML dir (default: /usr/share/ibus/component)
  -h, --help                  Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix)
            PREFIX="${2:?missing value for $1}"
            shift 2
            ;;
        --destdir)
            DESTDIR="${2:?missing value for $1}"
            shift 2
            ;;
        --ibus-component-dir)
            IBUS_COMPONENT_DIR="${2:?missing value for $1}"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

# Normalize trailing slashes (except root `/`).
[[ "$PREFIX" != "/" ]] && PREFIX="${PREFIX%/}"
[[ "$IBUS_COMPONENT_DIR" != "/" ]] && IBUS_COMPONENT_DIR="${IBUS_COMPONENT_DIR%/}"
DESTDIR="${DESTDIR%/}"

TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
ENGINE_SRC="$REPO_ROOT/bin/engine"
FRONTEND_BIN="$TARGET_DIR/release/ibus-engine-wetype"
BACKEND_BIN="$TARGET_DIR/x86_64-pc-windows-gnu/release/wetype-backend.exe"

for required in \
    "$FRONTEND_BIN" \
    "$BACKEND_BIN" \
    "$ENGINE_SRC/libwxhld.dll" \
    "$ENGINE_SRC/BuildIn/index.json"
do
    if [[ ! -f "$required" ]]; then
        echo "error: missing required artifact: $required" >&2
        echo "hint: build as a normal user first:" >&2
        echo "      cargo install-wetype" >&2
        echo "      cargo build-backend --locked" >&2
        echo "      cargo build --locked --release -p wetype-frontend-ibus" >&2
        exit 1
    fi
done

LIB_DIR="${DESTDIR}${PREFIX}/lib/wetype-linux"
SHARE_DIR="${DESTDIR}${PREFIX}/share/wetype-linux"
ENGINE_DST="${SHARE_DIR}/engine"
LICENSE_DIR="${DESTDIR}${PREFIX}/share/licenses/${LICENSE_NAME:-wetype-linux}"
XML_DST="${DESTDIR}${IBUS_COMPONENT_DIR}/wetype.xml"

echo "==> Installing binaries to ${LIB_DIR}..."
install -Dm755 "$FRONTEND_BIN" "${LIB_DIR}/ibus-engine-wetype"
install -Dm755 "$BACKEND_BIN" "${LIB_DIR}/wetype-backend.exe"

echo "==> Installing WeType engine assets to ${ENGINE_DST}..."
for dll in "${ENGINE_DLLS[@]}"; do
    if [[ ! -f "$ENGINE_SRC/$dll" ]]; then
        echo "error: missing engine DLL: $ENGINE_SRC/$dll" >&2
        exit 1
    fi
    install -Dm644 "$ENGINE_SRC/$dll" "${ENGINE_DST}/${dll}"
done

rm -rf "${ENGINE_DST}/BuildIn"
while IFS= read -r -d '' file; do
    rel="${file#"$ENGINE_SRC/BuildIn/"}"
    install -Dm644 "$file" "${ENGINE_DST}/BuildIn/${rel}"
done < <(find "$ENGINE_SRC/BuildIn" -type f -print0)

echo "==> Installing config example, license, and IBus component XML..."
install -Dm644 "$REPO_ROOT/config.example.toml" "${SHARE_DIR}/config.example.toml"
install -Dm644 "$REPO_ROOT/LICENSE" "${LICENSE_DIR}/LICENSE"

tmp_xml="$(mktemp)"
trap 'rm -f "$tmp_xml"' EXIT
escaped_exec="$(printf '%s' "${PREFIX}/lib/wetype-linux/ibus-engine-wetype" | sed 's/[&|\\]/\\&/g')"
sed "s|/usr/lib/wetype-linux/ibus-engine-wetype|${escaped_exec}|g" \
    "$REPO_ROOT/src/frontend/ibus/wetype.xml" > "$tmp_xml"
install -Dm644 "$tmp_xml" "$XML_DST"

if [[ -z "$DESTDIR" ]]; then
    if command -v ibus >/dev/null 2>&1; then
        if [[ "${EUID:-$(id -u)}" -eq 0 ]]; then
            ibus write-cache --system >/dev/null 2>&1 || true
        else
            ibus write-cache >/dev/null 2>&1 || true
        fi
    fi

    cat <<EOF
==> Installed wetype-linux to ${PREFIX}.
    Copy ${PREFIX}/share/wetype-linux/config.example.toml to
    ~/.config/wetype-linux/config.toml to customize settings.
    Add "WeType" in your desktop input source settings (re-login may be
    needed on GNOME/Wayland for IBus to detect the new component).
EOF
fi
