#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

RUST_DIR="$ROOT_DIR/desktop-rust"
BIN_DIR="$ROOT_DIR/bin"
mkdir -p "$BIN_DIR" "$ROOT_DIR/dist"

TAG="${1:-}"
if [ -z "$TAG" ]; then
  if [[ "${GITHUB_REF_NAME:-}" == v* ]]; then
    TAG="$GITHUB_REF_NAME"
  else
    APP_VER="$(grep -E '^version\s*=' "$RUST_DIR/Cargo.toml" | head -n 1 | sed -E 's/.*"([^"]+)".*/\1/')"
    TAG="v${APP_VER:-2.0.0}"
  fi
fi
DEB_VERSION="${TAG#v}"

RAW_ARCH="$(uname -m)"
case "$RAW_ARCH" in
  x86_64|amd64)
    ARCH="x86_64"
    DEB_ARCH="amd64"
    YTDLP_ASSET="yt-dlp_linux"
    ;;
  aarch64|arm64)
    ARCH="aarch64"
    DEB_ARCH="arm64"
    YTDLP_ASSET="yt-dlp_linux_aarch64"
    ;;
  *)
    echo "Arquitectura no soportada para empaquetado Linux: $RAW_ARCH" >&2
    exit 1
    ;;
esac

if [ ! -x "$BIN_DIR/yt-dlp" ] || [ "$(wc -c < "$BIN_DIR/yt-dlp")" -lt 1000000 ]; then
  echo "[0/5] Descargando yt-dlp standalone ($YTDLP_ASSET)..."
  curl -fSL --retry 3 "https://github.com/yt-dlp/yt-dlp/releases/latest/download/${YTDLP_ASSET}" -o "$BIN_DIR/yt-dlp"
  chmod 0755 "$BIN_DIR/yt-dlp"
fi

for tool in ffmpeg ffprobe deno yt-dlp; do
  if [ ! -x "$BIN_DIR/$tool" ]; then
    echo "Falta $BIN_DIR/$tool. Ejecuta primero ./scripts/bootstrap.sh o descarga el binario en bin/." >&2
    exit 1
  fi
done

echo "[1/5] Compilando !Download nativo en Rust + Tauri v2 ($ARCH)..."
(cd "$RUST_DIR" && cargo build --release)

RELEASE_BIN="$RUST_DIR/target/release/exclaim-download-rust"
if [ ! -x "$RELEASE_BIN" ]; then
  echo "No se encontró el binario compilado en $RELEASE_BIN" >&2
  exit 1
fi

DIST_BUNDLE="$ROOT_DIR/dist/exclaim-download"
rm -rf "$DIST_BUNDLE"
mkdir -p "$DIST_BUNDLE/bin"
cp "$RELEASE_BIN" "$DIST_BUNDLE/exclaim-download"
chmod 0755 "$DIST_BUNDLE/exclaim-download"
cp -a "$ROOT_DIR/static" "$DIST_BUNDLE/static"

for tool in ffmpeg ffprobe deno yt-dlp; do
  cp "$BIN_DIR/$tool" "$DIST_BUNDLE/bin/$tool"
  chmod 0755 "$DIST_BUNDLE/bin/$tool"
done

echo "[2/5] Verificando --self-check del binario compilado..."
"$DIST_BUNDLE/exclaim-download" --self-check

# ------------------------------------------------------------------
# 1) Portable .tar.gz
# ------------------------------------------------------------------
echo "[3/5] Generando archivo portable .tar.gz..."
TAR_OUT="$ROOT_DIR/dist/Download-Portable-${TAG}-linux-${ARCH}.tar.gz"
TAR_STAGE="$ROOT_DIR/build/tar-pkg"
rm -rf "$TAR_STAGE"
mkdir -p "$TAR_STAGE/exclaim-download"
cp -a "$DIST_BUNDLE/." "$TAR_STAGE/exclaim-download/"
cp "$ROOT_DIR/static/icon.png" "$TAR_STAGE/exclaim-download/exclaim-download.png"

cat > "$TAR_STAGE/exclaim-download/install-desktop.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
APP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS_DIR="$DATA_HOME/applications"
ICON_DIR="$DATA_HOME/icons/hicolor/512x512/apps"

mkdir -p "$APPS_DIR" "$ICON_DIR"
cp "$APP_DIR/exclaim-download.png" "$ICON_DIR/exclaim-download.png"

cat > "$APPS_DIR/exclaim-download.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=!Download
GenericName=Multimedia Downloader
Comment=Descarga video, audio y musica directo a USB con motor nativo Rust
Exec="$APP_DIR/exclaim-download" %U
Icon=exclaim-download
Terminal=false
Categories=AudioVideo;Video;Audio;Network;Utility;
Keywords=youtube;video;audio;downloader;yt-dlp;ffmpeg;
StartupNotify=true
StartupWMClass=exclaim-download
DESKTOP

chmod 0644 "$APPS_DIR/exclaim-download.desktop"
update-desktop-database -q "$APPS_DIR" 2>/dev/null || true
gtk-update-icon-cache -q -t -f "$DATA_HOME/icons/hicolor" 2>/dev/null || true
echo "Acceso directo instalado en $APPS_DIR/exclaim-download.desktop"
EOF

cat > "$TAR_STAGE/exclaim-download/uninstall-desktop.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -f "$DATA_HOME/applications/exclaim-download.desktop"
rm -f "$DATA_HOME/icons/hicolor/512x512/apps/exclaim-download.png"
update-desktop-database -q "$DATA_HOME/applications" 2>/dev/null || true
gtk-update-icon-cache -q -t -f "$DATA_HOME/icons/hicolor" 2>/dev/null || true
echo "Acceso directo eliminado."
EOF

chmod 0755 "$TAR_STAGE/exclaim-download/install-desktop.sh" "$TAR_STAGE/exclaim-download/uninstall-desktop.sh"
tar -C "$TAR_STAGE" -czf "$TAR_OUT" exclaim-download

# ------------------------------------------------------------------
# 2) .deb package
# ------------------------------------------------------------------
if command -v dpkg-deb >/dev/null 2>&1; then
  echo "[4/5] Generando paquete .deb ($DEB_ARCH)..."
  DEB_OUT="$ROOT_DIR/dist/Download-${TAG}-linux-${DEB_ARCH}.deb"
  DEB_STAGE="$ROOT_DIR/build/deb-pkg"
  rm -rf "$DEB_STAGE"
  mkdir -p \
    "$DEB_STAGE/DEBIAN" \
    "$DEB_STAGE/opt/exclaim-download" \
    "$DEB_STAGE/usr/bin" \
    "$DEB_STAGE/usr/share/applications" \
    "$DEB_STAGE/usr/share/icons/hicolor/512x512/apps"

  cp -a "$DIST_BUNDLE/." "$DEB_STAGE/opt/exclaim-download/"
  ln -s /opt/exclaim-download/exclaim-download "$DEB_STAGE/usr/bin/exclaim-download"
  cp "$ROOT_DIR/packaging/linux/exclaim-download.desktop" "$DEB_STAGE/usr/share/applications/exclaim-download.desktop"
  cp "$ROOT_DIR/static/icon.png" "$DEB_STAGE/usr/share/icons/hicolor/512x512/apps/exclaim-download.png"
  chmod 0644 "$DEB_STAGE/usr/share/applications/exclaim-download.desktop"
  chmod 0644 "$DEB_STAGE/usr/share/icons/hicolor/512x512/apps/exclaim-download.png"

  INSTALLED_SIZE="$(du -sk "$DEB_STAGE" | cut -f1)"
  cat > "$DEB_STAGE/DEBIAN/control" <<EOF
Package: exclaim-download
Version: ${DEB_VERSION}
Section: utils
Priority: optional
Architecture: ${DEB_ARCH}
Maintainer: Juan Corporation <https://github.com/juanpqsi279-lgtm/Download>
Installed-Size: ${INSTALLED_SIZE}
Depends: libc6, libwebkit2gtk-4.1-0 | libwebkit2gtk-4.0-37, libgtk-3-0t64 | libgtk-3-0, libayatana-appindicator3-1 | libappindicator3-1, xdg-utils
Homepage: https://github.com/juanpqsi279-lgtm/Download
Description: !Download multimedia downloader by Juan Corporation
 Aplicacion nativa en Rust y Tauri para descargar video, audio y musica directo a USB.
EOF
  chmod 0644 "$DEB_STAGE/DEBIAN/control"

  cat > "$DEB_STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
EOF
  cat > "$DEB_STAGE/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
EOF
  chmod 0755 "$DEB_STAGE/DEBIAN" "$DEB_STAGE/DEBIAN/postinst" "$DEB_STAGE/DEBIAN/postrm"

  dpkg-deb --build --root-owner-group "$DEB_STAGE" "$DEB_OUT"
else
  echo "[4/5] dpkg-deb no está disponible; omitiendo paquete .deb."
fi

# ------------------------------------------------------------------
# 3) .AppImage
# ------------------------------------------------------------------
echo "[5/5] Generando .AppImage ($ARCH)..."
TOOLS_DIR="$ROOT_DIR/build/tools"
mkdir -p "$TOOLS_DIR"
APPIMAGETOOL=""
if command -v appimagetool >/dev/null 2>&1; then
  APPIMAGETOOL="$(command -v appimagetool)"
else
  CACHED_TOOL="$TOOLS_DIR/appimagetool-${ARCH}.AppImage"
  if [ ! -x "$CACHED_TOOL" ]; then
    TOOL_URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${ARCH}.AppImage"
    curl -fSL --retry 3 "$TOOL_URL" -o "$CACHED_TOOL"
    chmod 0755 "$CACHED_TOOL"
  fi
  APPIMAGETOOL="$CACHED_TOOL"
fi

APPDIR="$ROOT_DIR/build/AppDir"
rm -rf "$APPDIR"
mkdir -p \
  "$APPDIR/usr/lib/exclaim-download" \
  "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/icons/hicolor/512x512/apps"

cp -a "$DIST_BUNDLE/." "$APPDIR/usr/lib/exclaim-download/"
ln -s ../lib/exclaim-download/exclaim-download "$APPDIR/usr/bin/exclaim-download"
cp "$ROOT_DIR/static/icon.png" "$APPDIR/usr/share/icons/hicolor/512x512/apps/exclaim-download.png"
cp "$ROOT_DIR/static/icon.png" "$APPDIR/exclaim-download.png"
cp "$ROOT_DIR/static/icon.png" "$APPDIR/.DirIcon"
cp "$ROOT_DIR/packaging/linux/exclaim-download.desktop" "$APPDIR/exclaim-download.desktop"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="$HERE/usr/lib/exclaim-download/bin:$PATH"
exec "$HERE/usr/lib/exclaim-download/exclaim-download" "$@"
EOF
chmod 0755 "$APPDIR/AppRun"

APPIMAGE_OUT="$ROOT_DIR/dist/Download-${TAG}-linux-${ARCH}.AppImage"
rm -f "$APPIMAGE_OUT"
ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --no-appstream "$APPDIR" "$APPIMAGE_OUT"
chmod 0755 "$APPIMAGE_OUT"

echo "Verificando .AppImage..."
APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGE_OUT" --self-check

echo ""
echo "Artefactos Linux Rust generados en dist/:"
ls -lh "$ROOT_DIR/dist"/Download*"${TAG}"* 2>/dev/null || ls -lh "$ROOT_DIR/dist"
