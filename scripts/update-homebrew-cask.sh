#!/usr/bin/env bash
set -euo pipefail

# Update packaging/homebrew/opengrip.rb with a release version and real SHA-256
# checksum for the macOS universal .dmg archive.
#
# Usage:
#   ./scripts/update-homebrew-cask.sh <version> <sha256-or-path-to-.sha256> [cask-path]

if [[ $# -lt 2 ]]; then
  echo "Usage: $0 <version> <sha256-or-sha256-file> [cask-path]" >&2
  exit 1
fi

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1#v}"
SHA_INPUT="$2"
CASK_PATH="${3:-${ROOT_DIR}/packaging/homebrew/opengrip.rb}"

if [[ -f "$SHA_INPUT" ]]; then
  SHA256="$(awk '{print $1; exit}' "$SHA_INPUT")"
else
  SHA256="$SHA_INPUT"
fi

if [[ ! "$SHA256" =~ ^[0-9a-fA-F]{64}$ ]]; then
  echo "ERROR: expected a 64-character hex SHA-256 digest, got: '$SHA256'" >&2
  exit 1
fi

SHA256="$(echo "$SHA256" | tr '[:upper:]' '[:lower:]')"

cat > "$CASK_PATH" <<EOF
cask "opengrip" do
  version "${VERSION}"
  sha256 "${SHA256}"

  url "https://github.com/joaquinocon/OpenGrip/releases/download/v#{version}/OpenGrip-#{version}-macos-universal.dmg"
  name "OpenGrip"
  desc "100% Native Rust SQL IDE and database workbench (DataGrip alternative)"
  homepage "https://github.com/joaquinocon/OpenGrip"

  depends_on macos: ">= :ventura"

  app "OpenGrip.app"

  zap trash: [
    "~/Library/Application Support/OpenGrip",
    "~/Library/Preferences/com.opengrip.app.plist",
    "~/.config/opengrip",
  ]
end
EOF

echo "Updated ${CASK_PATH} -> version ${VERSION} (sha256 ${SHA256})"
