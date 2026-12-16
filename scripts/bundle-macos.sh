#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_NAME="OpenGrip"
BIN_NAME="opengrip"
VERSION="${OPENGRIP_VERSION:-0.16.0}"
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
  STAGE_DIR="$(mktemp -d)"
  cp -R "$APP_BUNDLE" "$STAGE_DIR/"
  ln -s /Applications "$STAGE_DIR/Applications"
  rm -f "$DMG_PATH" "${DMG_PATH}.sha256"
  STAGE_MB="$(du -sm "$STAGE_DIR" | awk '{print $1}')"
  DMG_SIZE_MB=$((STAGE_MB + 32))
  hdiutil create \
    -volname "${APP_NAME} ${VERSION}" \
    -srcfolder "$STAGE_DIR" \
    -size "${DMG_SIZE_MB}m" \
    -ov \
    -format UDZO \
    "$DMG_PATH" >/dev/null
  rm -rf "$STAGE_DIR"
  if command -v shasum >/dev/null 2>&1; then
    (cd "$RELEASE_DIR" && shasum -a 256 "$(basename "$DMG_PATH")" > "$(basename "$DMG_PATH").sha256")
  fi
  echo "==> Done: $DMG_PATH"
else
  echo "==> Done: $APP_BUNDLE"
fi
