#!/usr/bin/env sh
OCHETOS_DIR="$(cd "$(dirname "$0")" && pwd)"
exec "$OCHETOS_DIR/ochetos.exe" "$@"
