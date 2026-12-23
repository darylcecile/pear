use crate::{Result, execute, io, runtime_dir, toolchain};
use pear_core::contracts::{BuildOptions, Toolchain};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) struct Cache {
    root: PathBuf,
    identity: Vec<u8>,
    tools: Toolchain,
    options: BuildOptions,
}

impl Cache {
    pub fn new(tools: &Toolchain, options: &BuildOptions) -> Result<Self> {
        let mut identity = b"pear-llvm-cache-v1\0".to_vec();
        for path in [
            runtime_dir().join("pear_runtime.h"),
            runtime_dir().join("pear_runtime.c"),
        ] {
            identity.extend(io(fs::read(path))?);
            identity.push(0);
        }
        identity.extend(execute(Command::new(&tools.clang).arg("--version"))?.stdout);
        identity.extend(tools.clang.as_os_str().as_encoded_bytes());
        identity.extend(tools.llvm_library.as_os_str().as_encoded_bytes());
        for path in [&tools.clang, &tools.llvm_library] {
            identity.extend(Sha256::digest(io(fs::read(path))?));
        }
        identity.extend(
            format!(
                "{:?}:{}:{}",
                options.target, options.optimize, options.debug
            )
            .bytes(),
        );
        if let Some(sysroot) = &tools.wasi_sysroot {
            identity.extend(sysroot.as_os_str().as_encoded_bytes());
            for name in ["lib/wasm32-wasi/libc.a", "lib/wasm32-wasip1/libc.a"] {
                let path = sysroot.join(name);
                if path.is_file() {
                    identity.extend(Sha256::digest(io(fs::read(path))?));
                }
            }
        }
        let root = options.cache_dir.join("llvm-artifacts");
        io(fs::create_dir_all(&root))?;
        Ok(Self {
            root: io(root.canonicalize())?,
            identity,
            tools: tools.clone(),
            options: options.clone(),
        })
    }

    fn key(&self, source: &str, extension: &str, dependency: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(&self.identity);
        hash.update(extension.as_bytes());
        hash.update([0]);
        hash.update(dependency.as_bytes());
        hash.update([0]);
        hash.update(source.as_bytes());
        format!("{:x}", hash.finalize())
    }

    /// Return the retained artifact and whether this call actually invoked Clang.
    pub fn artifact(&self, source: &str, extension: &str, work: &Path) -> Result<(PathBuf, bool)> {
        self.dependent_artifact(source, extension, "", work)
    }

    pub fn dependent_artifact(
        &self,
        source: &str,
        extension: &str,
        dependency: &str,
        work: &Path,
    ) -> Result<(PathBuf, bool)> {
        let key = self.key(source, extension, dependency);
        let artifact = self.root.join(format!("{key}.{extension}"));
        if artifact.is_file() {
            return Ok((artifact, false));
        }
        let input = self.root.join(format!("{key}.c"));
        let staged_input = work.join(format!("{key}.c"));
        let staged_output = work.join(format!("{key}.{extension}"));
        io(fs::write(&staged_input, source))?;
        io(fs::rename(&staged_input, &input))?;
        let mut command = toolchain::clang(&self.tools, &self.options);
        if extension == "ll" {
            command.args(["-S", "-emit-llvm"]);
        } else {
            command.arg("-c");
        }
        execute(command.arg(&input).arg("-o").arg(&staged_output))?;
        io(fs::rename(staged_output, &artifact))?;
        Ok((artifact, true))
    }
}

#[cfg(test)]
#[path = "../tests/support/cache.rs"]
mod tests;
