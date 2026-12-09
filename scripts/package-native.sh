#!/usr/bin/env bash
# Paquete de la app nativa (GPUI) para Linux: output/streamhive-native-linux-<arch>.tar.gz
# Contiene el estudio (streamhive-studio), el backend, livekit-server, la web de invitados y,
# si se indica FFMPEG_BIN o hay uno en runtime/bin, ffmpeg. Sin Electron ni navegador para el anfitrión.
set -euo pipefail
cd "$(dirname "$0")/.."
ARCH=$(uname -m); NAME="streamhive-native-linux-$ARCH"; OUT="output/$NAME"
cargo build --release --locked -p streamhive -p streamhive-studio
(cd frontend && bun run build)   # solo la parte de invitados se sirve desde aquí
LK=runtime/bin/livekit-server; [ -x "$LK" ] || bun scripts/install-livekit.mjs
rm -rf "$OUT" && mkdir -p "$OUT"
cp target/release/streamhive-studio "$OUT/streamhive-studio"
cp target/release/streamhive "$LK" "$OUT/"
cp -r frontend/dist "$OUT/web"
FF="${FFMPEG_BIN:-runtime/bin/ffmpeg}"
if [ -x "$FF" ]; then cp "$FF" "$OUT/ffmpeg"; else echo "Aviso: sin ffmpeg incluido; se usará el del sistema." >&2; fi
cp LICENSE packaging/THIRD_PARTY_NOTICES.md "$OUT/"
cp desktop/studio/assets/fonts/LICENSE "$OUT/LICENSE-LiberationSans.txt"
tar -czf "$OUT.tar.gz" -C output "$NAME"
ls -lh "$OUT.tar.gz"
