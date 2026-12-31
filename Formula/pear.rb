class Pear < Formula
  desc "Check, run and compile Pear programs"
  homepage "https://github.com/darylcecile/pear"
  head "https://github.com/darylcecile/pear.git", branch: "main"

  depends_on "rust" => :build
  depends_on "llvm@20"
  depends_on "openssl@3"

  uses_from_macos "curl"

  on_macos do
    depends_on arch: :arm64
    depends_on macos: :sequoia
  end

  on_linux do
    depends_on "pkgconf" => :build
    depends_on arch: :x86_64
    depends_on "fontconfig"
  end

  def install
    ENV["LLVM_SYS_201_PREFIX"] = formula_opt_prefix("llvm@20")
    system "cargo", "install", *std_cargo_args(path: "crates/pear-cli")
    system "cargo", "build", "--locked", "--release", "--lib", "-p", "pear-ui-host"
    system "cargo", "build", "--locked", "--release", "--lib", "-p", "pear-scheduler"
    (pkgshare/"runtime").install Dir["runtime/*.{c,h,inc}"]
    (pkgshare/"runtime").install "runtime/desktop"
    (pkgshare/"runtime/ui").install "runtime/ui/bindings.c", "runtime/ui/pear_ui.h",
                                    "target/release/libpear_ui_host.a",
                                    "target/release/#{shared_library("libpear_ui_host")}"
    (pkgshare/"runtime/scheduler").install "target/release/libpear_scheduler.a",
                                           "target/release/#{shared_library("libpear_scheduler")}"
    pkgshare.install "stdlib", "examples", "docs"

    if OS.linux?
      # Pear compiles C at runtime and finds ../share/pear relative to the executable.
      llvm_bin = formula_opt_bin("llvm@20")
      includes = "#{formula_opt_include("curl")}:#{formula_opt_include("openssl@3")}"
      libs = %w[curl openssl@3 fontconfig].map { |dep| formula_opt_lib(dep) }.join(":")
      loader_libs = "#{formula_opt_lib("llvm@20")}:#{libs}"
      bin.env_script_all_files libexec,
                               PEAR_CLANG:       "${PEAR_CLANG:-#{llvm_bin}/clang}",
                               PEAR_LLVM_CONFIG: "${PEAR_LLVM_CONFIG:-#{llvm_bin}/llvm-config}",
                               CPATH:            "#{includes}${CPATH:+:$CPATH}",
                               LIBRARY_PATH:     "#{libs}${LIBRARY_PATH:+:$LIBRARY_PATH}",
                               LD_LIBRARY_PATH:  "#{loader_libs}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}",
                               LD_RUN_PATH:      "#{libs}${LD_RUN_PATH:+:$LD_RUN_PATH}"
    end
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

    (testpath/"tasks.pr").write <<~EOS
      fn seven() -> Int { 7 }
      let answer = async seven()
      log(await answer)
    EOS
    assert_equal "7\n", shell_output("#{bin}/pear run tasks.pr")
    system bin/"pear", "compile", "tasks.pr", "-o", "tasks"
    assert_equal "7\n", shell_output("./tasks")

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
