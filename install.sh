#!/usr/bin/env bash
# Instala L-EFCS en el perfil del usuario.
set -euo pipefail
cd "$(dirname "$0")"

cargo build --release
install -Dm755 target/release/l-efcs "$HOME/.local/bin/l-efcs"
install -Dm644 assets/l-efcs.png "$HOME/.local/share/icons/hicolor/256x256/apps/l-efcs.png"
install -Dm644 assets/l-efcs.desktop "$HOME/.local/share/applications/l-efcs.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
echo "L-EFCS instalado. Abrilo desde el lanzador o con: l-efcs"
