#!/usr/bin/env bash
# Instala el paquete nativo (output/streamhive-native-linux-<arch>.tar.gz) solo para el usuario actual.
# Uso: bash scripts/package-native.sh && bash scripts/install-native-linux.sh
set -euo pipefail
cd "$(dirname "$0")/.."
ARCH=$(uname -m); PKG="output/streamhive-native-linux-$ARCH.tar.gz"
[ -f "$PKG" ] || { echo "Falta $PKG: ejecuta primero scripts/package-native.sh" >&2; exit 1; }
D="$HOME/.local/opt/streamhive"
rm -rf "$D"; mkdir -p "$D" "$HOME/.local/bin" "$HOME/.local/share/applications"
tar -xzf "$PKG" -C "$D" --strip-components=1
ln -sf "$D/streamhive-studio" "$HOME/.local/bin/streamhive"
for s in 16 24 32 48 64 128 256 512; do
  mkdir -p "$HOME/.local/share/icons/hicolor/${s}x${s}/apps"
  cp "desktop/electron/build/icons/${s}x${s}.png" "$HOME/.local/share/icons/hicolor/${s}x${s}/apps/streamhive-studio.png"
done
rm -f "$HOME/.local/share/applications/streamhive.desktop" "$HOME/.local/share/icons/hicolor/512x512/apps/streamhive.png"
# El nombre del .desktop coincide con el app_id de la ventana (streamhive-studio): así GNOME/KDE le ponen el icono.
cat > "$HOME/.local/share/applications/streamhive-studio.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=StreamHive
Comment=Estudio de directos y grabación
Exec=$D/streamhive-studio
Icon=streamhive-studio
Terminal=false
Categories=AudioVideo;Video;
StartupWMClass=streamhive-studio
DESK
gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
echo "Instalado en $D (comando: streamhive)"
