#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_NAME="OpenGrip"
BIN_NAME="opengrip"
VERSION="${OPENGRIP_VERSION:-0.17.0}"
ARCH="$(uname -m)"
if [[ -z "${ARCH_LABEL:-}" ]]; then
  if [[ "$ARCH" == "arm64" ]]; then
    ARCH_LABEL="arm64"
  else
    ARCH_LABEL="x86_64"
  fi
fi

CREATE_DMG=1
ZIP_APP=0
SKIP_BUILD=0
for arg in "$@"; do
  case "$arg" in
    --no-dmg) CREATE_DMG=0 ;;
    --zip-app) ZIP_APP=1 ;;
    --skip-build) SKIP_BUILD=1 ;;
    *)
      echo "Usage: $0 [--no-dmg] [--zip-app] [--skip-build]" >&2
      exit 1
      ;;
  esac
done

RELEASE_DIR="$ROOT_DIR/target/release"
APP_BUNDLE="$RELEASE_DIR/${APP_NAME}.app"
CONTENTS_DIR="$APP_BUNDLE/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"
APP_ZIP_PATH="$RELEASE_DIR/${APP_NAME}-${VERSION}-macos-${ARCH_LABEL}.app.zip"
DMG_PATH="$RELEASE_DIR/${APP_NAME}-${VERSION}-macos-${ARCH_LABEL}.dmg"

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "==> Building ${APP_NAME} v${VERSION} (release)..."
  cargo build --release --manifest-path "$ROOT_DIR/Cargo.toml" -p opengrip-app
fi

BIN_PATH="${BIN_PATH:-$RELEASE_DIR/$BIN_NAME}"
if [[ ! -x "$BIN_PATH" ]]; then
  echo "error: release binary not found at $BIN_PATH" >&2
  exit 1
fi

echo "==> Assembling ${APP_BUNDLE}..."
rm -rf "$APP_BUNDLE"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"
cp "$BIN_PATH" "$MACOS_DIR/$BIN_NAME"
chmod +x "$MACOS_DIR/$BIN_NAME"
cp "$ROOT_DIR/packaging/macos/Info.plist" "$CONTENTS_DIR/Info.plist"

# Sync Info.plist version with VERSION if overridden.
if command -v /usr/libexec/PlistBuddy >/dev/null 2>&1; then
  /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" "$CONTENTS_DIR/Info.plist" || true
  /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $VERSION" "$CONTENTS_DIR/Info.plist" || true
fi

# Generate OpenGrip.icns from packaging/macos/icon.svg when macOS icon tools are available.
ICON_SVG="$ROOT_DIR/packaging/macos/icon.svg"
if [[ -f "$ICON_SVG" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  TMP_ICON_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_ICON_DIR"' EXIT
  BASE_PNG=""
  ICON_RENDERER=""
  if command -v rsvg-convert >/dev/null 2>&1; then
    rsvg-convert -w 1024 -h 1024 "$ICON_SVG" -o "$TMP_ICON_DIR/icon_1024.png" && BASE_PNG="$TMP_ICON_DIR/icon_1024.png" && ICON_RENDERER="rsvg-convert"
  elif command -v swift >/dev/null 2>&1; then
    cat > "$TMP_ICON_DIR/render_svg.swift" <<'SWIFT'
import Cocoa
import WebKit

let args = CommandLine.arguments
guard args.count >= 3 else { exit(1) }
let svgURL = URL(fileURLWithPath: args[1])
let outURL = URL(fileURLWithPath: args[2])
let canvasSize = NSSize(width: 1024, height: 1024)

let app = NSApplication.shared
app.setActivationPolicy(.prohibited)

final class SvgRenderer: NSObject, WKNavigationDelegate {
    let webView: WKWebView
    let outURL: URL

    init(outURL: URL) {
        self.outURL = outURL
        let config = WKWebViewConfiguration()
        self.webView = WKWebView(frame: NSRect(origin: .zero, size: canvasSize), configuration: config)
        super.init()
        self.webView.setValue(false, forKey: "drawsBackground")
        self.webView.navigationDelegate = self
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        fputs("WebView navigation failed: \(error)\n", stderr)
        exit(1)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        fputs("WebView provisional navigation failed: \(error)\n", stderr)
        exit(1)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        fputs("WebView content process terminated\n", stderr)
        exit(1)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        let snapConfig = WKSnapshotConfiguration()
        snapConfig.rect = NSRect(origin: .zero, size: canvasSize)
        snapConfig.snapshotWidth = 1024
        webView.takeSnapshot(with: snapConfig) { image, error in
            guard let image = image,
                  let tiff = image.tiffRepresentation,
                  let rep = NSBitmapImageRep(data: tiff),
                  let target = NSBitmapImageRep(
                      bitmapDataPlanes: nil,
                      pixelsWide: 1024,
                      pixelsHigh: 1024,
                      bitsPerSample: 8,
                      samplesPerPixel: 4,
                      hasAlpha: true,
                      isPlanar: false,
                      colorSpaceName: .deviceRGB,
                      bytesPerRow: 0,
                      bitsPerPixel: 0
                  ) else {
                fputs("Failed to snapshot SVG: \(String(describing: error))\n", stderr)
                exit(1)
            }
            NSGraphicsContext.saveGraphicsState()
            if let ctx = NSGraphicsContext(bitmapImageRep: target) {
                NSGraphicsContext.current = ctx
                ctx.imageInterpolation = .high
                NSColor.clear.setFill()
                NSRect(origin: .zero, size: canvasSize).fill()
                rep.draw(in: NSRect(origin: .zero, size: canvasSize))
            }
            NSGraphicsContext.restoreGraphicsState()
            guard let png = target.representation(using: .png, properties: [:]) else {
                exit(1)
            }
            do {
                try png.write(to: self.outURL)
                exit(0)
            } catch {
                fputs("Failed to write PNG: \(error)\n", stderr)
                exit(1)
            }
        }
    }
}

guard let svgText = try? String(contentsOf: svgURL, encoding: .utf8) else { exit(1) }
let html = """
<!doctype html>
<html>
<head><style>
html, body { margin: 0; padding: 0; width: 1024px; height: 1024px; background: transparent; overflow: hidden; }
svg { width: 1024px; height: 1024px; display: block; }
</style></head>
<body>\(svgText)</body>
</html>
"""
let renderer = SvgRenderer(outURL: outURL)
DispatchQueue.main.asyncAfter(deadline: .now() + 12.0) {
    fputs("Timed out rendering SVG via WKWebView\n", stderr)
    exit(1)
}
renderer.webView.loadHTMLString(html, baseURL: svgURL.deletingLastPathComponent())
app.run()
SWIFT
    swift "$TMP_ICON_DIR/render_svg.swift" "$ICON_SVG" "$TMP_ICON_DIR/icon_1024.png" >/dev/null 2>&1 || true
    if [[ -f "$TMP_ICON_DIR/icon_1024.png" ]]; then
      BASE_PNG="$TMP_ICON_DIR/icon_1024.png"
      ICON_RENDERER="WKWebView (transparent RGBA)"
    fi
  fi

  if [[ -z "$BASE_PNG" ]] && command -v qlmanage >/dev/null 2>&1; then
    qlmanage -t -s 1024 -o "$TMP_ICON_DIR" "$ICON_SVG" >/dev/null 2>&1 || true
    if [[ -f "$TMP_ICON_DIR/icon.svg.png" ]]; then
      BASE_PNG="$TMP_ICON_DIR/icon.svg.png"
      ICON_RENDERER="qlmanage"
    fi
  fi

  if [[ -n "$BASE_PNG" && -f "$BASE_PNG" ]]; then
    ICONSET_DIR="$TMP_ICON_DIR/OpenGrip.iconset"
    mkdir -p "$ICONSET_DIR"
    for sz in 16 32 128 256 512; do
      sips -z "$sz" "$sz" "$BASE_PNG" --out "$ICONSET_DIR/icon_${sz}x${sz}.png" >/dev/null
      sz2=$((sz * 2))
      sips -z "$sz2" "$sz2" "$BASE_PNG" --out "$ICONSET_DIR/icon_${sz}x${sz}@2x.png" >/dev/null
    done
    iconutil -c icns "$ICONSET_DIR" -o "$RESOURCES_DIR/${APP_NAME}.icns"
    echo "==> Generated ${APP_NAME}.icns via ${ICON_RENDERER}"
  else
    cp "$ICON_SVG" "$RESOURCES_DIR/icon.svg"
    echo "==> Skipped .icns rasterization (no SVG rasterizer available); copied icon.svg"
  fi
fi

# Optional code signing (use SIGNING_IDENTITY="-" for ad-hoc or a Developer ID Application certificate).
if [[ -n "${SIGNING_IDENTITY:-}" ]] && command -v codesign >/dev/null 2>&1; then
  echo "==> Signing ${APP_BUNDLE} with identity '${SIGNING_IDENTITY}'..."
  codesign --force --deep --options runtime --sign "$SIGNING_IDENTITY" "$APP_BUNDLE"
fi

if [[ "$ZIP_APP" -eq 1 ]]; then
  echo "==> Archiving ${APP_BUNDLE} to ${APP_ZIP_PATH}..."
  rm -f "$APP_ZIP_PATH" "${APP_ZIP_PATH}.sha256"
  if command -v ditto >/dev/null 2>&1; then
    ditto -c -k --sequesterRsrc --keepParent "$APP_BUNDLE" "$APP_ZIP_PATH"
  else
    (cd "$RELEASE_DIR" && zip -qry "$(basename "$APP_ZIP_PATH")" "$(basename "$APP_BUNDLE")")
  fi
  if command -v shasum >/dev/null 2>&1; then
    (cd "$RELEASE_DIR" && shasum -a 256 "$(basename "$APP_ZIP_PATH")" > "$(basename "$APP_ZIP_PATH").sha256")
  fi
fi

if [[ "$CREATE_DMG" -eq 1 ]] && command -v hdiutil >/dev/null 2>&1; then
  echo "==> Creating DMG at ${DMG_PATH}..."
  rm -f "$DMG_PATH" "${DMG_PATH}.sha256"
  DMG_BG="$ROOT_DIR/packaging/macos/dmg-background.png"
  VOL_ICON="$RESOURCES_DIR/${APP_NAME}.icns"
  DMG_CREATED=0

  if command -v create-dmg >/dev/null 2>&1; then
    STAGE_DIR="$(mktemp -d)"
    cp -R "$APP_BUNDLE" "$STAGE_DIR/"
    CREATE_DMG_ARGS=(
      --volname "${APP_NAME} ${VERSION}"
      --window-pos 200 120
      --window-size 660 400
      --icon-size 116
      --text-size 13
      --icon "${APP_NAME}.app" 180 184
      --hide-extension "${APP_NAME}.app"
      --app-drop-link 480 184
      --no-internet-enable
      --format UDZO
    )
    if [[ -f "$DMG_BG" ]]; then
      CREATE_DMG_ARGS+=(--background "$DMG_BG")
    fi
    if [[ -f "$VOL_ICON" ]]; then
      CREATE_DMG_ARGS+=(--volicon "$VOL_ICON")
    fi
    if create-dmg "${CREATE_DMG_ARGS[@]}" "$DMG_PATH" "$STAGE_DIR"; then
      DMG_CREATED=1
      echo "==> Styled DMG created via create-dmg"
    else
      echo "==> Warning: create-dmg failed (e.g. headless Finder); falling back to hdiutil"
      rm -f "$DMG_PATH"
    fi
    rm -rf "$STAGE_DIR"
  fi

  if [[ "$DMG_CREATED" -eq 0 ]]; then
    STAGE_DIR="$(mktemp -d)"
    cp -R "$APP_BUNDLE" "$STAGE_DIR/"
    ln -s /Applications "$STAGE_DIR/Applications"
    if [[ -f "$DMG_BG" ]]; then
      mkdir -p "$STAGE_DIR/.background"
      cp "$DMG_BG" "$STAGE_DIR/.background/background.png"
    fi
    if [[ -f "$VOL_ICON" ]]; then
      cp "$VOL_ICON" "$STAGE_DIR/.VolumeIcon.icns"
    fi
    STAGE_MB="$(du -sm "$STAGE_DIR" | awk '{print $1}')"
    DMG_SIZE_MB=$((STAGE_MB + 32))
    RW_DMG="${DMG_PATH%.dmg}-rw.dmg"
    rm -f "$RW_DMG"
    hdiutil create \
      -volname "${APP_NAME} ${VERSION}" \
      -srcfolder "$STAGE_DIR" \
      -size "${DMG_SIZE_MB}m" \
      -ov \
      -format UDRW \
      "$RW_DMG" >/dev/null
    ATTACH_OUT="$(hdiutil attach -readwrite -noverify -noautoopen "$RW_DMG" 2>/dev/null || true)"
    MOUNT_DEV="$(echo "$ATTACH_OUT" | awk '/^\/dev\// {print $1; exit}')"
    MOUNT_DIR="$(echo "$ATTACH_OUT" | awk -F'\t' '/\/Volumes\// {print $NF; exit}')"
    if [[ -n "$MOUNT_DIR" && -d "$MOUNT_DIR" ]]; then
      if command -v SetFile >/dev/null 2>&1 && [[ -f "$MOUNT_DIR/.VolumeIcon.icns" ]]; then
        SetFile -a C "$MOUNT_DIR" || true
      fi
      if command -v osascript >/dev/null 2>&1; then
        osascript <<OSA >/dev/null 2>&1 || true
tell application "Finder"
  tell disk "${APP_NAME} ${VERSION}"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {200, 120, 860, 520}
    set viewOptions to the icon view options of container window
    set arrangement of viewOptions to not arranged
    set icon size of viewOptions to 116
    set text size of viewOptions to 13
    if exists file ".background:background.png" then
      set background picture of viewOptions to file ".background:background.png"
    end if
    set position of item "${APP_NAME}.app" of container window to {180, 184}
    set position of item "Applications" of container window to {480, 184}
    close
    open
    update without registering applications
    delay 2
    close
  end tell
end tell
OSA
      fi
      sync
      hdiutil detach "${MOUNT_DEV:-$MOUNT_DIR}" >/dev/null 2>&1 || hdiutil detach -force "${MOUNT_DEV:-$MOUNT_DIR}" >/dev/null 2>&1 || true
    fi
    hdiutil convert "$RW_DMG" -format UDZO -imagekey zlib-level=9 -ov -o "$DMG_PATH" >/dev/null
    rm -f "$RW_DMG"
    rm -rf "$STAGE_DIR"
  fi

  if command -v shasum >/dev/null 2>&1; then
    (cd "$RELEASE_DIR" && shasum -a 256 "$(basename "$DMG_PATH")" > "$(basename "$DMG_PATH").sha256")
  fi
  echo "==> Done: $DMG_PATH"
else
  echo "==> Done: $APP_BUNDLE"
fi
