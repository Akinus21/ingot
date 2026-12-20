class Ingot < Formula
  desc "Cast web pages into standalone apps for the Iron browser runtime"
  homepage "https://github.com/Akinus21/ingot"
  version "{{VERSION}}"
  url "{{URL}}"
  sha256 "{{SHA256}}"

  depends_on "gtk4"
  depends_on "libadwaita"

  resource "desktop" do
    url "https://github.com/Akinus21/ingot/releases/download/v{{VERSION}}/com.akinus21.ingot.desktop"
    sha256 "{{DESKTOP_SHA256}}"
  end

  resource "icon" do
    url "https://github.com/Akinus21/ingot/releases/download/v{{VERSION}}/com.akinus21.ingot.svg"
    sha256 "{{ICON_SHA256}}"
  end

  def install
    bin.install "ingot" => "ingot.bin"

    (bin/"ingot").write <<~SH
      #!/bin/bash
      cd "$(dirname "#{bin}/ingot.bin")"
      exec ./ingot.bin "$@"
    SH

    resource("desktop").stage do
      (share/"applications").install "com.akinus21.ingot.desktop"
    end

    resource("icon").stage do
      (share/"icons/hicolor/scalable/apps").install "com.akinus21.ingot.svg"
    end
  end

  test do
    assert_match "ingot", shell_output("#{bin}/ingot --version 2>&1 || true")
  end
end
