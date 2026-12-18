class Kestrel < Formula
  desc "Tailscale client and system daemon for macOS"
  homepage "https://github.com/timwedde/kestrel"
  head "file://#{File.dirname(__dir__)}", using: :git, branch: "master"

  depends_on "cmake" => :build
  depends_on "rust" => :build
  depends_on :macos

  def install
    system "cargo", "install", *std_cargo_args, "--bins"
  end

  service do
    run [opt_bin/"kestreld"]
    require_root true
    keep_alive true
  end

  test do
    assert_match "kestrel", shell_output("#{bin}/kestrel --version")
  end
end
