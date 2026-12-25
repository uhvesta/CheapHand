#!/usr/bin/env python3
"""Writes the Homebrew formula of cheaphand and the cask of its desktop app for one release.

usage: tools/tap.py VERSION FOLDER_OR_SUMS TAP [URL]

FOLDER_OR_SUMS is the folder with the release's archives, or its SHA256SUMS. TAP is a checkout of
uhvesta/homebrew-tap, or any folder. URL is where the archives are, and that of the release on
GitHub unless it is given: a file:// one tries them before there is a release. It publishes nothing.
"""

import hashlib
import re
import sys
from pathlib import Path

REPOSITORY = "https://github.com/uhvesta/CheapHand"

FORMULA = """\
class Cheaphand < Formula
  desc "Lean coding agent for the terminal, on GitHub's Copilot SDK"
  homepage "@HOME@"
  version "@VERSION@"
  license "MIT"

  # Its npm fetches the Copilot runtime.
  depends_on "node"

  on_macos do
    on_arm do
      url "@URL@/cheaphand-@VERSION@-macos_arm64.tar.gz"
      sha256 "@macos_arm64@"
    end

    on_intel do
      url "@URL@/cheaphand-@VERSION@-macos_x86_64.tar.gz"
      sha256 "@macos_x86_64@"
    end
  end

  on_linux do
    on_arm do
      url "@URL@/cheaphand-@VERSION@-linux_arm64.tar.gz"
      sha256 "@linux_arm64@"
    end

    on_intel do
      url "@URL@/cheaphand-@VERSION@-linux_x86_64.tar.gz"
      sha256 "@linux_x86_64@"
    end
  end

  def install
    bin.install "cheaphand"
    prefix.install "LICENSES-OF-CRATES.txt", "THIRD-PARTY-NOTICES.md"
    generate_completions_from_executable(bin/"cheaphand", "completions")
  end

  def caveats
    <<~EOS
      The first start offers to fetch the Copilot runtime (about 250 MB) into ~/.cheaphand.
      cheaphand uses the GitHub sign-in that is here, such as that of gh. The account needs Copilot.
      After an upgrade, run:
        cheaphand setup
    EOS
  end

  test do
    assert_match "cheaphand #{version}", shell_output("#{bin}/cheaphand --version")
  end
end
"""

CASK = """\
cask "cheaphand-desktop" do
  version "@VERSION@"
  sha256 "@app@"

  url "@CASK_URL@/cheaphand-desktop-#{version}-macos.zip"
  name "cheaphand"
  desc "Desktop app of the cheaphand coding agent"
  homepage "@HOME@"

  # Its npm fetches the Copilot runtime.
  depends_on formula: "node"
  depends_on macos: ">= :big_sur"

  app "cheaphand.app"

  # The app is signed by no developer that Apple knows, so macOS would refuse to open it from a
  # download until the quarantine mark comes off.
  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/cheaphand.app"]
  end

  caveats <<~EOS
    The first start offers to fetch the Copilot runtime (about 250 MB) into ~/.cheaphand.
    cheaphand uses the GitHub sign-in that is here, such as that of gh. The account needs Copilot.
  EOS
end
"""


def sum_of(place: Path, name: str) -> str:
    if place.is_dir():
        return hashlib.sha256((place / name).read_bytes()).hexdigest()
    for line in place.read_text().splitlines():
        digest, _, file = line.partition(" ")
        if file.lstrip(" *") == name:
            return digest
    sys.exit(f"{name} isn't in {place}")


def main() -> None:
    if len(sys.argv) not in (4, 5):
        sys.exit(__doc__)
    version, place, tap = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        sys.exit(f"{version} is no version")
    release = f"{REPOSITORY}/releases/download/v"
    here = sys.argv[4].rstrip("/") if len(sys.argv) == 5 else ""
    fills = {
        "HOME": REPOSITORY,
        "VERSION": version,
        "URL": here or release + version,
        "CASK_URL": here or release + "#{version}",
        "app": sum_of(place, f"cheaphand-desktop-{version}-macos.zip"),
    }
    for system in ("macos_arm64", "macos_x86_64", "linux_arm64", "linux_x86_64"):
        fills[system] = sum_of(place, f"cheaphand-{version}-{system}.tar.gz")
    for file, text in (
        ("Formula/cheaphand.rb", FORMULA),
        ("Casks/cheaphand-desktop.rb", CASK),
    ):
        for key, value in fills.items():
            text = text.replace(f"@{key}@", value)
        (tap / file).parent.mkdir(parents=True, exist_ok=True)
        (tap / file).write_text(text)
        print(f"{tap / file}: {version}")


main()
