#!/usr/bin/env bash
# `tauri bundle` arma el AppImage con el complemento GTK de linuxdeploy (mete GTK, GDK, Pango… que
# la 1.x necesitaba por WebKit): la 2.0 no usa nada de eso. Lo rehace solo con el programa, su
# .desktop y sus iconos, con las mismas herramientas que Tauri dejó en su caché (linuxdeploy y su
# complemento de AppImage), y reemplaza al de Tauri: `appimage.sh archivo.AppImage`. Las
# bibliotecas que el programa abre al vuelo (libxkbcommon, Wayland, X11, Vulkan/GL) son las del
# sistema, como en el .deb. Después hay que volver a firmar el AppImage (su .sig).
set -euo pipefail
OUT="$(realpath "${1:?uso: appimage.sh archivo.AppImage}")"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TOOLS="${TAURI_TOOLS:-$HOME/.cache/tauri}"
BIN="${IUREDITOR_BIN:-$HERE/src-tauri/target/release/iureditor}"
DEB_DESKTOP="$(find "$HERE/src-tauri/target/release/bundle/deb" -name iureditor.desktop -path '*/usr/share/applications/*' | head -1)"
[ -x "$TOOLS/linuxdeploy-x86_64.AppImage" ] || { echo "falta linuxdeploy en $TOOLS" >&2; exit 1; }
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
APPDIR="$WORK/iureditor.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications"
install -m 755 "$BIN" "$APPDIR/usr/bin/iureditor"
# El mismo .desktop que el .deb (asociación de .md y esquema iureditor://).
if [ -n "$DEB_DESKTOP" ]; then
  cp "$DEB_DESKTOP" "$APPDIR/usr/share/applications/iureditor.desktop"
else
  printf '[Desktop Entry]\nType=Application\nName=iureditor\nExec=iureditor %%U\nIcon=iureditor\nCategories=Office;\nMimeType=text/markdown;x-scheme-handler/iureditor\nTerminal=false\n' \
    > "$APPDIR/usr/share/applications/iureditor.desktop"
fi
for s in 32x32 128x128; do
  mkdir -p "$APPDIR/usr/share/icons/hicolor/$s/apps"
  cp "$HERE/src-tauri/icons/$s.png" "$APPDIR/usr/share/icons/hicolor/$s/apps/iureditor.png"
done
(
  cd "$WORK"
  PATH="$TOOLS:$PATH" APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 LDAI_OUTPUT="$WORK/nuevo.AppImage" \
    "$TOOLS/linuxdeploy-x86_64.AppImage" --appdir "$APPDIR" \
    --desktop-file "$APPDIR/usr/share/applications/iureditor.desktop" \
    --icon-file "$APPDIR/usr/share/icons/hicolor/128x128/apps/iureditor.png" \
    --output appimage > "$WORK/linuxdeploy.log" 2>&1 || { tail -30 "$WORK/linuxdeploy.log" >&2; exit 1; }
)
mv "$WORK/nuevo.AppImage" "$OUT"
chmod 755 "$OUT"
ls -la "$OUT"
