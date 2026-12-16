#!/usr/bin/env bash
set -euo pipefail

# Package OpenGrip for Linux into:
#   - OpenGrip-<version>-linux-<arch>.tar.gz
#   - OpenGrip-<version>-linux-<arch>.deb   (when dpkg-deb is available)
#   - OpenGrip-<version>-linux-<arch>.AppImage (when appimagetool is available)
# plus matching .sha256 checksum files for every generated artifact.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${OPENGRIP_VERSION:-$(grep -m1 '^version = ' "${ROOT_DIR}/Cargo.toml" | sed 's/version = "\(.*\)"/\1/')}"
ARCH_LABEL="${ARCH_LABEL:-x86_64}"
DEB_ARCH="${DEB_ARCH:-amd64}"
BIN_PATH="${BIN_PATH:-${ROOT_DIR}/target/release/opengrip}"
OUT_DIR="${OUT_DIR:-${ROOT_DIR}/dist}"

if [[ ! -f "$BIN_PATH" ]]; then
  echo "ERROR: Linux binary not found at $BIN_PATH" >&2
  echo "Run: cargo build --release -p opengrip-app" >&2
  exit 1
fi

mkdir -p "$OUT_DIR"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

write_sha256() {
  local file="$1"
  local dir base
  dir="$(dirname "$file")"
  base="$(basename "$file")"
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$dir" && sha256sum "$base" > "${base}.sha256")
  else
    (cd "$dir" && shasum -a 256 "$base" > "${base}.sha256")
  fi
}

# 1. Portable tar.gz archive
TAR_STAGE="${WORK_DIR}/opengrip-${VERSION}-linux-${ARCH_LABEL}"
mkdir -p "$TAR_STAGE"
cp "$BIN_PATH" "${TAR_STAGE}/opengrip"
chmod 0755 "${TAR_STAGE}/opengrip"
cp "${ROOT_DIR}/packaging/linux/opengrip.desktop" "${TAR_STAGE}/opengrip.desktop"
cp "${ROOT_DIR}/packaging/macos/icon.svg" "${TAR_STAGE}/opengrip.svg"
cp "${ROOT_DIR}/LICENSE" "${TAR_STAGE}/LICENSE"

TAR_OUT="${OUT_DIR}/OpenGrip-${VERSION}-linux-${ARCH_LABEL}.tar.gz"
tar -czf "$TAR_OUT" -C "$WORK_DIR" "opengrip-${VERSION}-linux-${ARCH_LABEL}"
write_sha256 "$TAR_OUT"
echo "Built: $TAR_OUT"

# 2. Debian (.deb) package
if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_ROOT="${WORK_DIR}/deb"
  mkdir -p \
    "${DEB_ROOT}/DEBIAN" \
    "${DEB_ROOT}/usr/bin" \
    "${DEB_ROOT}/usr/share/applications" \
    "${DEB_ROOT}/usr/share/icons/hicolor/scalable/apps"

  cp "$BIN_PATH" "${DEB_ROOT}/usr/bin/opengrip"
  chmod 0755 "${DEB_ROOT}/usr/bin/opengrip"
  cp "${ROOT_DIR}/packaging/linux/opengrip.desktop" "${DEB_ROOT}/usr/share/applications/opengrip.desktop"
  cp "${ROOT_DIR}/packaging/macos/icon.svg" "${DEB_ROOT}/usr/share/icons/hicolor/scalable/apps/opengrip.svg"

  INSTALLED_KB="$(du -sk "${DEB_ROOT}/usr" | awk '{print $1}')"
  cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: opengrip
Version: ${VERSION}
Section: database
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_KB}
Depends: libc6, libfontconfig1, libvulkan1, libxcb1, libxkbcommon0, libxkbcommon-x11-0
Recommends: libsecret-tools
Maintainer: OpenGrip Contributors <https://github.com/joaquinocon/OpenGrip>
Homepage: https://github.com/joaquinocon/OpenGrip
Description: Fast 100% Rust native SQL IDE and database workbench
 OpenGrip is an open-source DataGrip alternative built with GPUI supporting
 PostgreSQL, MySQL/MariaDB, Oracle, SQL Server, Redis, MongoDB, ClickHouse,
 DuckDB, SQLite, LibSQL/Turso, Snowflake, and BigQuery.
EOF

  DEB_OUT="${OUT_DIR}/OpenGrip-${VERSION}-linux-${ARCH_LABEL}.deb"
  dpkg-deb --build --root-owner-group "$DEB_ROOT" "$DEB_OUT"
  write_sha256 "$DEB_OUT"
  echo "Built: $DEB_OUT"
else
  echo "Skipping .deb (dpkg-deb not found)"
fi

# 3. AppImage bundle
if command -v appimagetool >/dev/null 2>&1; then
  APPDIR="${WORK_DIR}/OpenGrip.AppDir"
  mkdir -p \
    "${APPDIR}/usr/bin" \
    "${APPDIR}/usr/share/applications" \
    "${APPDIR}/usr/share/icons/hicolor/scalable/apps"

  cp "$BIN_PATH" "${APPDIR}/usr/bin/opengrip"
  chmod 0755 "${APPDIR}/usr/bin/opengrip"
  cp "${ROOT_DIR}/packaging/linux/opengrip.desktop" "${APPDIR}/opengrip.desktop"
  cp "${ROOT_DIR}/packaging/linux/opengrip.desktop" "${APPDIR}/usr/share/applications/opengrip.desktop"
  cp "${ROOT_DIR}/packaging/macos/icon.svg" "${APPDIR}/opengrip.svg"
  cp "${ROOT_DIR}/packaging/macos/icon.svg" "${APPDIR}/usr/share/icons/hicolor/scalable/apps/opengrip.svg"

  cat > "${APPDIR}/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec "${HERE}/usr/bin/opengrip" "$@"
EOF
  chmod 0755 "${APPDIR}/AppRun"

  APPIMAGE_OUT="${OUT_DIR}/OpenGrip-${VERSION}-linux-${ARCH_LABEL}.AppImage"
  ARCH="$ARCH_LABEL" appimagetool --appimage-extract-and-run "$APPDIR" "$APPIMAGE_OUT" \
    || ARCH="$ARCH_LABEL" appimagetool "$APPDIR" "$APPIMAGE_OUT"
  chmod 0755 "$APPIMAGE_OUT"
  write_sha256 "$APPIMAGE_OUT"
  echo "Built: $APPIMAGE_OUT"
else
  echo "Skipping .AppImage (appimagetool not found)"
fi
