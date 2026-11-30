#!/usr/bin/env bash
# `tauri bundle` siempre pone en el .deb `Depends: libwebkit2gtk-4.1-0, libgtk-3-0` (los de la 1.x),
# pero la 2.0 no usa WebKit ni GTK: solo glibc y, al abrir la ventana, libxkbcommon (X11/Wayland).
# Rehace el .deb con esas dependencias: `deb-deps.sh archivo.deb`. Después hay que volver a
# firmar el .deb (su .sig) para el actualizador.
set -euo pipefail
DEB="${1:?uso: deb-deps.sh archivo.deb}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
dpkg-deb -R "$DEB" "$WORK/pkg"
# La glibc más nueva que pide el programa.
GLIBC="$(objdump -T "$WORK/pkg/usr/bin/iureditor" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1)"
DEPENDS="libc6 (>= $GLIBC), libxkbcommon0"
sed -i "s/^Depends:.*/Depends: $DEPENDS/" "$WORK/pkg/DEBIAN/control"
grep -q "^Depends: $DEPENDS\$" "$WORK/pkg/DEBIAN/control"
dpkg-deb --root-owner-group -Zxz -b "$WORK/pkg" "$WORK/nuevo.deb" > /dev/null
mv "$WORK/nuevo.deb" "$DEB"
dpkg-deb -f "$DEB" Package Version Depends
