#!/usr/bin/env sh
TEKMOR_DIR="$(cd "$(dirname "$0")" && pwd)"
exec "$TEKMOR_DIR/tekmor.exe" "$@"
