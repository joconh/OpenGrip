cask "opengrip" do
  version "0.20.0"
  sha256 :no_check

  url "https://github.com/joconh/OpenGrip/releases/download/v#{version}/OpenGrip-#{version}-macos-universal.dmg"
  name "OpenGrip"
  desc "100% Native Rust SQL IDE and database workbench (DataGrip alternative)"
  homepage "https://github.com/joconh/OpenGrip"

  depends_on macos: ">= :ventura"

  app "OpenGrip.app"

  zap trash: [
    "~/Library/Application Support/OpenGrip",
    "~/Library/Preferences/com.opengrip.app.plist",
    "~/.config/opengrip",
  ]
end
