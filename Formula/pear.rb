class Pear < Formula
  desc "Check, run and compile Pear programs"
  homepage "https://github.com/darylcecile/pear"
  head "https://github.com/darylcecile/pear.git", branch: "main"

  depends_on "rust" => :build
  depends_on arch: :arm64
  depends_on "llvm@20"
  depends_on macos: :sequoia
  depends_on "openssl@3"

  def install
    ENV["LLVM_SYS_201_PREFIX"] = Formula["llvm@20"].opt_prefix
    system "cargo", "build", "--locked", "--release", "-p", "pear-cli", "--bin", "pear"
    system "cargo", "build", "--locked", "--release", "-p", "pear-ui-host"
    bin.install "target/release/pear"
    (share/"pear/runtime").install Dir["runtime/*.{c,h,inc}"]
    (share/"pear/runtime").install "runtime/desktop"
    (share/"pear/runtime/ui").install "runtime/ui/bindings.c", "runtime/ui/pear_ui.h",
                                      "target/release/libpear_ui_host.a",
                                      "target/release/libpear_ui_host.dylib"
    (share/"pear").install "stdlib", "examples", "docs"
  end

  test do
    (testpath/"main.pr").write <<~EOS
      import std.process as process
      let output = try process.run("printf", ["%s", "pear"])
      log(output.stdout)
    EOS
    assert_equal "pear\n", shell_output("#{bin}/pear run main.pr")
    system bin/"pear", "compile", "main.pr", "-o", "main"
    assert_equal "pear\n", shell_output("./main")

    (testpath/"window.pr").write <<~EOS
      import std.ui as ui
      view Hello() { Text("Hello") }
      var window = try ui.open("Hello", headless: true)
      ui.draw(mut window, view { Hello() })
      log(len(ui.audit(window)).to_string())
      ui.close(mut window)
    EOS
    assert_equal "0\n", shell_output("#{bin}/pear run window.pr")
  end
end
