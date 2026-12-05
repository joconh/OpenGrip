cask "opengrip" do
  arch arm: "arm64", intel: "x86_64"

  version "0.8.0"
  sha256 arm:   :no_check, # Update with release SHA-256 from OpenGrip-0.8.0-macos-arm64.dmg.sha256
         intel: :no_check  # Update with release SHA-256 from OpenGrip-0.8.0-macos-x86_64.dmg.sha256

  url "https://github.com/opengrip/opengrip/releases/download/v#{version}/OpenGrip-#{version}-macos-#{arch}.dmg"
  name "OpenGrip"
  desc "Open-source native Rust & GPUI SQL IDE for macOS"
  homepage "https://github.com/opengrip/opengrip"

  depends_on macos: ">= :ventura"

  app "OpenGrip.app"
  binary "#{appdir}/OpenGrip.app/Contents/MacOS/opengrip"

  zap trash: [
    "~/Library/Application Support/OpenGrip",
    "~/Library/Caches/dev.opengrip.OpenGrip",
    "~/Library/Preferences/dev.opengrip.OpenGrip.plist",
  ]
end
