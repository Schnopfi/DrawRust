#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

echo "[rustdraw] Building optimized release binary..."
cargo build --release

BIN_DIR="$HOME/.local/bin"
APP_DIR="$HOME/.local/share/applications"
ICON_SVG_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
ICON_PNG_DIR="$HOME/.local/share/icons/hicolor/256x256/apps"

echo "[rustdraw] Installing binary to $BIN_DIR/rustdraw..."
install -Dm755 "$REPO_ROOT/target/release/drawrust" "$BIN_DIR/rustdraw"
ln -sfn "$BIN_DIR/rustdraw" "$BIN_DIR/drawrust"

echo "[rustdraw] Installing icons..."
install -Dm644 "$REPO_ROOT/assets/icon.svg" "$ICON_SVG_DIR/rustdraw.svg"
install -Dm644 "$REPO_ROOT/assets/icon.png" "$ICON_PNG_DIR/rustdraw.png"

echo "[rustdraw] Writing desktop entry..."
mkdir -p "$APP_DIR"
cat > "$APP_DIR/rustdraw.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=DrawRust
GenericName=Zeichen- & Notiz-App
Comment=GPU-beschleunigte Zeichen- und Notiz-App für Wacom & Maus
Exec=$BIN_DIR/rustdraw
Icon=rustdraw
Terminal=false
Categories=Graphics;Office;Utility;
Keywords=rustdraw;drawrust;draw;notes;onenote;wacom;
StartupWMClass=rustdraw
StartupNotify=true
EOF

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "[rustdraw] Done! Start via 'rustdraw', 'drawrust', or the app launcher (DrawRust)."
