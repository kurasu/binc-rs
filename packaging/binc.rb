# The Homebrew formula. `formula.sh` fills in the version and the checksums, for a repository with the name homebrew-tap.
class Binc < Formula
  desc "Browse, edit and serve binc documents, live with others"
  homepage "https://github.com/kurasu/binc-rs"
  version "@VERSION@"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/kurasu/binc-rs/releases/download/v@VERSION@/binc-v@VERSION@-aarch64-apple-darwin.tar.gz"
      sha256 "@aarch64-apple-darwin@"
    end
    on_intel do
      url "https://github.com/kurasu/binc-rs/releases/download/v@VERSION@/binc-v@VERSION@-x86_64-apple-darwin.tar.gz"
      sha256 "@x86_64-apple-darwin@"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/kurasu/binc-rs/releases/download/v@VERSION@/binc-v@VERSION@-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "@aarch64-unknown-linux-gnu@"
    end
    on_intel do
      url "https://github.com/kurasu/binc-rs/releases/download/v@VERSION@/binc-v@VERSION@-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "@x86_64-unknown-linux-gnu@"
    end
  end

  def install
    bin.install "binc", "binc-server"
    bash_completion.install "completions/binc.bash" => "binc"
    fish_completion.install "completions/binc.fish"
    zsh_completion.install "completions/_binc"
  end

  test do
    system bin/"binc", "new", "test.binc"
    system bin/"binc", "add", "test.binc", "--name", "Soups"
    assert_match "Soups", shell_output("#{bin}/binc tree test.binc")
    assert_match version.to_s, shell_output("#{bin}/binc-server --version")
  end
end
