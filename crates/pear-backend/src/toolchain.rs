use crate::{Result, error, execute, runtime_dir};
use pear_core::contracts::{BuildOptions, Target, Toolchain};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(test)]
#[path = "../tests/support/toolchain.rs"]
mod tests;

#[cfg(target_os = "macos")]
fn homebrew_opt() -> &'static Path {
    Path::new(if cfg!(target_arch = "aarch64") {
        "/opt/homebrew/opt"
    } else {
        "/usr/local/opt"
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn libcrypto() -> PathBuf {
    homebrew_opt().join("openssl@3/lib/libcrypto.3.dylib")
}

fn find(variable: &str, candidates: &[&str]) -> Result<PathBuf> {
    if let Some(value) = env::var_os(variable) {
        if Path::new(&value).components().count() == 1 {
            for directory in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
                let path = directory.join(&value);
                if path.is_file() {
                    return Ok(path);
                }
            }
        }
        return Ok(PathBuf::from(value));
    }
    // Versioned Homebrew tools are not on PATH. Prefer them over Apple Clang.
    #[cfg(target_os = "macos")]
    {
        let package = if variable == "PEAR_WASM_LD" {
            "lld@20"
        } else {
            "llvm@20"
        };
        let bin = homebrew_opt().join(package).join("bin");
        for candidate in candidates {
            let path = bin.join(candidate);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    for candidate in candidates {
        for directory in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
            let path = directory.join(candidate);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    Err(error(format!(
        "cannot find {}; set {variable}",
        candidates.join(" or ")
    )))
}

/// Resolve configured tools and fail before writing output when a tool is absent.
pub fn discover_toolchain(require_wasm: bool) -> Result<Toolchain> {
    let clang = find("PEAR_CLANG", &["clang-20", "clang"])?;
    let version = execute(Command::new(&clang).arg("--version"))?;
    let version = String::from_utf8_lossy(&version.stdout);
    if !version.contains("clang version 20.") {
        return Err(error(format!("LLVM 20 Clang is required; found {version}")));
    }
    let llvm_library = if let Some(path) = env::var_os("PEAR_LLVM_LIBRARY") {
        PathBuf::from(path)
    } else {
        let config = find("PEAR_LLVM_CONFIG", &["llvm-config-20", "llvm-config"])?;
        let output = execute(Command::new(config).args(["--link-shared", "--libfiles"]))?;
        PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
    };
    if !llvm_library.is_file() {
        return Err(error(format!(
            "LLVM library is missing: {}",
            llvm_library.display()
        )));
    }
    let (wasm_ld, wasi_sysroot) = if require_wasm {
        let linker = find("PEAR_WASM_LD", &["wasm-ld-20", "wasm-ld"])?;
        execute(Command::new(&linker).arg("--version"))?;
        let root = env::var_os("PEAR_WASI_SYSROOT")
            .map(PathBuf::from)
            .ok_or_else(|| error("set PEAR_WASI_SYSROOT to a WASI SDK sysroot"))?;
        if !root.join("lib/wasm32-wasi/libc.a").is_file()
            && !root.join("lib/wasm32-wasip1/libc.a").is_file()
        {
            return Err(error(
                "PEAR_WASI_SYSROOT does not contain a wasm32 WASI libc",
            ));
        }
        (Some(linker), Some(root))
    } else {
        (None, None)
    };
    Ok(Toolchain {
        clang,
        llvm_library,
        wasm_ld,
        wasi_sysroot,
    })
}

pub(crate) fn clang(tools: &Toolchain, options: &BuildOptions) -> Command {
    let mut command = Command::new(&tools.clang);
    command.args([
        "-std=c11",
        "-fPIC",
        "-ffunction-sections",
        "-fdata-sections",
        "-Werror=implicit-function-declaration",
    ]);
    command.arg(format!("-O{}", options.optimize));
    command.arg("-I").arg(runtime_dir());
    if options.debug {
        command.arg("-g");
    }
    if options.target == Target::Wasm {
        command.args(["--target=wasm32-wasi", "-DPEAR_WASM=1"]);
        if let Some(root) = &tools.wasi_sysroot {
            command.arg(format!("--sysroot={}", root.display()));
        }
    } else {
        command.arg("-D_POSIX_C_SOURCE=200809L");
        #[cfg(target_os = "macos")]
        command
            .arg("-isystem")
            .arg(homebrew_opt().join("openssl@3/include"));
    }
    command
}

pub(crate) fn link_flags(command: &mut Command) {
    #[cfg(target_os = "macos")]
    command
        .args(["-Wl,-dead_strip", "-Wl,-dead_strip_dylibs", "-lcurl"])
        .arg(libcrypto());
    #[cfg(not(target_os = "macos"))]
    command.args([
        "-Wl,--gc-sections",
        "-Wl,--as-needed",
        "-pthread",
        "-lcurl",
        "-lcrypto",
        "-lm",
        "-ldl",
    ]);
}

pub(crate) fn desktop(command: &mut Command) -> Result<()> {
    let sources = runtime_dir().join("desktop");
    #[cfg(target_os = "macos")]
    command
        .arg(sources.join("appkit.m"))
        .args(["-fobjc-arc", "-framework", "AppKit"]);
    #[cfg(not(target_os = "macos"))]
    {
        let gtk = execute(Command::new("pkg-config").args(["--cflags", "--libs", "gtk+-3.0"]))?;
        let flags =
            String::from_utf8(gtk.stdout).map_err(|_| error("invalid GTK compiler flags"))?;
        command
            .arg(sources.join("gtk.c"))
            .args(flags.split_whitespace());
    }
    Ok(())
}

pub(crate) fn ui_host(shared: bool) -> Result<PathBuf> {
    runtime_library(
        "std.ui",
        "ui",
        "pear-ui-host",
        shared,
        &["release", "debug"],
    )
}

pub(crate) fn scheduler(shared: bool) -> Result<PathBuf> {
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    runtime_library("async", "scheduler", "pear-scheduler", shared, &[profile])
}

fn runtime_library(
    feature: &str,
    folder: &str,
    package: &str,
    shared: bool,
    profiles: &[&str],
) -> Result<PathBuf> {
    let extension = if shared {
        env::consts::DLL_EXTENSION
    } else {
        "a"
    };
    let name = format!("lib{}.{extension}", package.replace('-', "_"));
    let runtime = runtime_dir();
    let packaged = runtime.join(folder).join(&name);
    if packaged.is_file() {
        return Ok(packaged);
    }
    // An installed CLI must not silently pick up an unrelated build or a library from cwd.
    if runtime == Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime") {
        let exe = io_current_exe()?;
        let bin = exe.parent().unwrap_or(&exe);
        let root = env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| runtime.join("../target"));
        let local = [bin.to_owned(), bin.parent().unwrap_or(bin).to_owned()];
        for dir in local
            .into_iter()
            .chain(profiles.iter().map(|p| root.join(p)))
        {
            let path = dir.join(&name);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    let release = if cfg!(debug_assertions) {
        ""
    } else {
        " --release"
    };
    Err(error(format!(
        "{feature} requires {name}; reinstall the matching toolkit or run `cargo build{release} -p {package} --locked`"
    )))
}

fn io_current_exe() -> Result<PathBuf> {
    std::env::current_exe().map_err(|e| error(format!("cannot locate the Pear executable: {e}")))
}

pub(crate) fn link_scheduler(command: &mut Command, library: &Path) {
    command.arg(library);
    #[cfg(target_os = "macos")]
    command.arg("-liconv");
    #[cfg(target_os = "linux")]
    command.args(["-lgcc_s", "-lutil", "-lrt"]);
}

pub(crate) fn link_ui(command: &mut Command, host: &Path) {
    command.arg(host);
    #[cfg(target_os = "macos")]
    {
        command.args(["-lc++", "-lobjc", "-liconv"]);
        for framework in [
            "AppKit",
            "Carbon",
            "Foundation",
            "CoreFoundation",
            "CoreGraphics",
            "CoreText",
            "CoreVideo",
            "Metal",
            "QuartzCore",
            "IOSurface",
            "IOKit",
            "ApplicationServices",
            "SystemConfiguration",
            "Security",
        ] {
            command.args(["-framework", framework]);
        }
    }
    #[cfg(target_os = "linux")]
    command.args(["-lfontconfig", "-lgcc_s", "-lutil", "-lrt"]);
}

pub(crate) fn compile_wasm(tools: &Toolchain, objects: &[PathBuf], output: &Path) -> Result<()> {
    let root = tools
        .wasi_sysroot
        .as_ref()
        .ok_or_else(|| error("WASI sysroot is missing"))?;
    let libraries = ["wasm32-wasi", "wasm32-wasip1"]
        .into_iter()
        .map(|target| root.join("lib").join(target))
        .find(|path| path.join("libc.a").is_file())
        .ok_or_else(|| error("WASI libc is missing"))?;
    let builtins = env::var_os("PEAR_WASI_BUILTINS")
        .map(PathBuf::from)
        .or_else(|| {
            [
                libraries.join("libclang_rt.builtins-wasm32.a"),
                root.join("../lib/clang/20/lib/wasi/libclang_rt.builtins-wasm32.a"),
                root.join("../lib/clang/20/lib/wasm32-unknown-wasi/libclang_rt.builtins.a"),
            ]
            .into_iter()
            .find(|path| path.is_file())
        })
        .ok_or_else(|| error("set PEAR_WASI_BUILTINS to libclang_rt.builtins-wasm32.a"))?;
    let linker = tools
        .wasm_ld
        .as_ref()
        .ok_or_else(|| error("wasm-ld is missing"))?;
    execute(
        Command::new(linker)
            .arg("-L")
            .arg(&libraries)
            .arg(libraries.join("crt1-command.o"))
            .args(objects)
            .args(["-lc", "-lm"])
            .arg(builtins)
            .args(["-z", "stack-size=1048576"])
            .arg("-o")
            .arg(output),
    )?;
    Ok(())
}

pub(crate) fn path_cstring(path: &Path) -> Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| error("a tool path contains a NUL byte"))
}
