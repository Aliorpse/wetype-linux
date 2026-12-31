#!/usr/bin/env bash
set -euo pipefail

PREFIX="${PREFIX:-/usr/local}"
DESTDIR="${DESTDIR:-}"
IBUS_COMPONENT_DIR="${IBUS_COMPONENT_DIR:-/usr/share/ibus/component}"

usage() {
    cat <<'EOF'
Usage: ./scripts/uninstall.sh [OPTIONS]

Remove system files installed by ./scripts/install.sh.
User configuration (~/.config/wetype-linux) and user data
(~/.local/share/wetype-linux) are preserved.

Options:
  --prefix <dir>              Install prefix used during install (default: /usr/local, or $PREFIX)
  --destdir <dir>             Staging root (default: empty, or $DESTDIR)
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

[[ "$PREFIX" != "/" ]] && PREFIX="${PREFIX%/}"
[[ "$IBUS_COMPONENT_DIR" != "/" ]] && IBUS_COMPONENT_DIR="${IBUS_COMPONENT_DIR%/}"
DESTDIR="${DESTDIR%/}"

rm -rf \
    "${DESTDIR}${PREFIX}/lib/wetype-linux" \
    "${DESTDIR}${PREFIX}/share/wetype-linux" \
    "${DESTDIR}${PREFIX}/share/licenses/${LICENSE_NAME:-wetype-linux}"
rm -f "${DESTDIR}${IBUS_COMPONENT_DIR}/wetype.xml"

if [[ -z "$DESTDIR" ]]; then
    if command -v ibus >/dev/null 2>&1; then
        if [[ "${EUID:-$(id -u)}" -eq 0 ]]; then
            ibus write-cache --system >/dev/null 2>&1 || true
        else
            ibus write-cache >/dev/null 2>&1 || true
        fi
    fi

    cat <<EOF
==> Uninstalled wetype-linux from ${PREFIX}.
    User files were kept untouched:
      ~/.config/wetype-linux
      ~/.local/share/wetype-linux
EOF
fi
