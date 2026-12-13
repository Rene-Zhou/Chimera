# v2 稳定渠道模板，由 release-v2.yml 在 Release 公开后填充版本和校验和。
cask "chimera" do
  version "2.0.0"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"

  url "https://github.com/Rene-Zhou/Chimera/releases/download/v#{version}/Chimera.dmg"
  name "Chimera"
  desc "Modern native CHM reader for macOS"
  homepage "https://github.com/Rene-Zhou/Chimera"
  depends_on macos: :sonoma

  app "Chimera.app"

  zap trash: [
    "~/Library/Application Support/io.github.rene.chimera",
    "~/Library/Caches/io.github.rene.chimera",
    "~/Library/Preferences/io.github.rene.chimera.plist",
    "~/Library/Application Support/Chimera",
    "~/Library/Caches/Chimera",
  ]
end
