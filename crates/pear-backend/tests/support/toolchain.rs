use super::*;
use crate::WorkDir;
use std::{fs, os::unix::ffi::OsStringExt};

#[test]
fn discovery_checks_environment_and_wasi_link_inputs() {
    if let Ok(case) = env::var("PEAR_TOOLCHAIN_TEST") {
        match case.as_str() {
            "fallback" => {
                let path = find("PEAR_TEST_TOOL", &["missing-tool", "true"]).unwrap();
                assert_eq!(path, Path::new("/usr/bin/true"));
                let errors = find("PEAR_TEST_TOOL", &["missing-tool", "also-missing"]).unwrap_err();
                assert_eq!(
                    errors[0].message,
                    "cannot find missing-tool or also-missing; set PEAR_TEST_TOOL"
                );
            }
            "path" | "automatic" => {
                let tools = discover_toolchain(false).unwrap();
                assert!(tools.clang.is_file());
                assert!(tools.llvm_library.is_file());
            }
            "incompatible" => assert!(
                discover_toolchain(false).unwrap_err()[0]
                    .message
                    .contains("LLVM 20 Clang is required")
            ),
            "no-path" => {
                #[cfg(target_os = "macos")]
                {
                    let tools = discover_toolchain(false).unwrap();
                    assert!(tools.clang.starts_with(homebrew_opt().join("llvm@20/bin")));
                }
                #[cfg(not(target_os = "macos"))]
                assert!(
                    discover_toolchain(false).unwrap_err()[0]
                        .message
                        .contains("cannot find")
                );
            }
            "no-root" => assert!(
                discover_toolchain(true).unwrap_err()[0]
                    .message
                    .contains("PEAR_WASI_SYSROOT")
            ),
            "wasm-inputs" => {
                let mut tools = discover_toolchain(false).unwrap();
                let options = BuildOptions {
                    cache_dir: Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../target/backend-toolchain-tests"),
                    ..Default::default()
                };
                let work = WorkDir::new(&options).unwrap();
                let output = work.path.join("output.wasm");
                assert!(
                    compile_wasm(&tools, &[], &output).unwrap_err()[0]
                        .message
                        .contains("sysroot")
                );
                tools.wasi_sysroot = Some(work.path.clone());
                assert!(
                    compile_wasm(&tools, &[], &output).unwrap_err()[0]
                        .message
                        .contains("libc")
                );
                let libraries = work.path.join("lib/wasm32-wasip1");
                fs::create_dir_all(&libraries).unwrap();
                fs::write(libraries.join("libc.a"), "").unwrap();
                assert!(
                    compile_wasm(&tools, &[], &output).unwrap_err()[0]
                        .message
                        .contains("BUILTINS")
                );
                fs::write(libraries.join("libclang_rt.builtins-wasm32.a"), "").unwrap();
                assert!(
                    compile_wasm(&tools, &[], &output).unwrap_err()[0]
                        .message
                        .contains("wasm-ld")
                );
                let missing = work.path.join("wasm-ld");
                tools.wasm_ld = Some(missing.clone());
                let errors = compile_wasm(&tools, &[], &output).unwrap_err();
                assert_eq!(errors[0].code, "P500");
                // Under Linux emulation posix_spawn can succeed and the child exits 127.
                let expected = match Command::new(&missing).output() {
                    Err(_) => format!("cannot execute {}:", missing.display()),
                    Ok(child) => {
                        assert_eq!(child.status.code(), Some(127));
                        format!("{} failed ({}):", missing.display(), child.status)
                    }
                };
                assert!(errors[0].message.starts_with(&expected), "{errors:?}");
                assert!(!output.exists());
            }
            _ => panic!("unknown test case"),
        }
        return;
    }
    let tools = discover_toolchain(false).unwrap();
    let parent = tools.clang.parent().unwrap();
    for case in [
        "fallback",
        "path",
        "automatic",
        "incompatible",
        "no-path",
        "no-root",
        "wasm-inputs",
    ] {
        let mut child = Command::new(env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "toolchain::tests::discovery_checks_environment_and_wasi_link_inputs",
                "--nocapture",
            ])
            .env("PEAR_TOOLCHAIN_TEST", case)
            .env_remove("PEAR_WASI_BUILTINS");
        match case {
            "fallback" => {
                child
                    .env_remove("PEAR_TEST_TOOL")
                    .env("PATH", "/nonexistent:/usr/bin");
            }
            "path" => {
                child
                    .env("PEAR_CLANG", tools.clang.file_name().unwrap())
                    .env("PATH", parent);
            }
            "automatic" | "no-path" => {
                child
                    .env_remove("PEAR_CLANG")
                    .env_remove("PEAR_LLVM_CONFIG")
                    .env_remove("PEAR_LLVM_LIBRARY");
                if case == "no-path" {
                    child.env("PATH", "/nonexistent");
                }
            }
            "incompatible" => {
                child.env("PEAR_CLANG", "/usr/bin/true");
            }
            "no-root" => {
                child.env_remove("PEAR_WASI_SYSROOT");
            }
            _ => {}
        }
        let output = child.output().unwrap();
        assert!(
            output.status.success(),
            "{case}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let invalid = PathBuf::from(std::ffi::OsString::from_vec(b"bad\0path".to_vec()));
    assert!(
        path_cstring(&invalid).unwrap_err()[0]
            .message
            .contains("NUL")
    );
}
