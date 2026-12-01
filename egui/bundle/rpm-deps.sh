#!/usr/bin/env bash
# `tauri bundle` siempre pone en el .rpm `libwebkit2gtk-4.1.so.0` y `libgtk-3.so.0` (los de la 1.x),
# pero la 2.0 no usa WebKit ni GTK: solo glibc y, al abrir la ventana, libxkbcommon (X11/Wayland).
# Rehace el .rpm con rpmbuild (mismo contenido) y esas dependencias, por soname para que sirvan en
# Fedora y openSUSE: `rpm-deps.sh archivo.rpm`. Además la versión preliminar va como `2.0.0~rc.N`
# (RPM ordena `~` antes de la final). Después hay que volver a firmar el .rpm (su .sig).
# Necesita rpm, rpm2cpio, cpio y objdump.
set -euo pipefail
RPM="$(realpath "${1:?uso: rpm-deps.sh archivo.rpm}")"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
q() { rpm -qp --qf "$1" "$RPM"; }
NAME="$(q '%{NAME}')"
VERSION="$(q '%{VERSION}' | tr '-' '~')"
RELEASE="$(q '%{RELEASE}')"
mkdir -p "$WORK/root"
# El rpm2cpio de Ubuntu 22.04 termina con error en los .rpm de Tauri aunque extrae todo: se
# comprueba que salió el programa.
(cd "$WORK/root" && { rpm2cpio "$RPM" || true; } | cpio -idm --quiet)
[ -x "$WORK/root/usr/bin/iureditor" ] || { echo "no se pudo extraer $RPM" >&2; exit 1; }
GLIBC="$(objdump -T "$WORK/root/usr/bin/iureditor" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)"
{
  echo "Name: $NAME"
  echo "Version: $VERSION"
  echo "Release: $RELEASE"
  echo "Summary: $(q '%{SUMMARY}')"
  echo "License: $(q '%{LICENSE}')"
  echo "BuildArch: x86_64"
  echo "AutoReqProv: no"
  echo "Requires: libc.so.6($GLIBC)(64bit)"
  echo "Requires: libxkbcommon.so.0()(64bit)"
  echo
  echo "%description"
  q '%{DESCRIPTION}'
  echo
  echo
  echo "%install"
  echo "cp -a '$WORK/root/.' %{buildroot}/"
  echo
  echo "%files"
  (cd "$WORK/root" && find . -type f -o -type l) | sed 's|^\.||; s|.*|"&"|'
} > "$WORK/pkg.spec"
rpmbuild -bb --quiet \
  --define "_topdir $WORK/top" \
  --define "debug_package %{nil}" \
  --define "__os_install_post %{nil}" \
  --define "_build_id_links none" \
  "$WORK/pkg.spec"
mv "$(find "$WORK/top/RPMS" -name '*.rpm' | head -1)" "$RPM"
rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE}\n' "$RPM"
rpm -qp --requires "$RPM" | grep -v '^rpmlib('
