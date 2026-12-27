use crate::{
    DESKTOP_RUNTIME_FILES, RUNTIME_FILES, Result, WorkDir, error, execute, io, runtime_dir,
    toolchain,
};
use pear_core::contracts::{BuildOptions, Toolchain};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) struct Cache {
    root: PathBuf,
    identity: Sha256,
    tools: Toolchain,
    options: BuildOptions,
}

impl Cache {
    pub fn with_ui_host(mut self, host: Option<&Path>) -> Result<Self> {
        if let Some(host) = host {
            let digests = self.root.join("tool-digests-v1");
            for path in [
                runtime_dir().join("ui/pear_ui.h"),
                runtime_dir().join("ui/bindings.c"),
                host.into(),
            ] {
                self.identity.update(tool_digest(&path, &digests)?.0);
            }
        }
        Ok(self)
    }

    pub fn new(tools: &Toolchain, options: &BuildOptions, desktop: bool) -> Result<Self> {
        let root = options.cache_dir.join("llvm-artifacts");
        io(fs::create_dir_all(&root))?;
        let root = io(root.canonicalize())?;
        let digests = root.join("tool-digests-v1");
        io(fs::create_dir_all(&digests))?;
        let mut identity = b"pear-llvm-cache-v2\0".to_vec();
        let runtime = runtime_dir();
        let desktop_files = if desktop { DESKTOP_RUNTIME_FILES } else { &[] };
        for name in RUNTIME_FILES.iter().chain(desktop_files) {
            let path = runtime.join(name);
            let source = fs::read(&path).map_err(|failure| {
                error(format!(
                    "cannot read Pear runtime file {}: {failure}; reinstall the matching Pear toolkit or upgrade your Homebrew installation",
                    path.display()
                ))
            })?;
            identity.extend(source);
            identity.push(0);
        }
        identity.extend(execute(Command::new(&tools.clang).arg("--version"))?.stdout);
        identity.extend(tools.clang.as_os_str().as_encoded_bytes());
        identity.extend(tools.llvm_library.as_os_str().as_encoded_bytes());
        for path in [&tools.clang, &tools.llvm_library] {
            identity.extend(tool_digest(path, &digests)?.0);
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
                    identity.extend(tool_digest(&path, &digests)?.0);
                }
            }
        }
        Ok(Self {
            root,
            identity: Sha256::new_with_prefix(identity),
            tools: tools.clone(),
            options: options.clone(),
        })
    }

    fn key(&self, source: &str, extension: &str, dependency: &str) -> String {
        let mut hash = self.identity.clone();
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

fn file_stamp(metadata: &fs::Metadata) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    )
}

/// Retain content digests across compiler processes, returning whether bytes were hashed.
fn tool_digest(path: &Path, directory: &Path) -> Result<([u8; 32], bool)> {
    let path = io(path.canonicalize())?;
    let mut file = io(fs::File::open(&path))?;
    // ctime catches same-size writes even if a tool restores the original mtime;
    // device/inode and the resolved path catch replacements and symlink retargets.
    let stamp = file_stamp(&io(file.metadata())?);
    let mut key = Sha256::new();
    key.update(path.as_os_str().as_encoded_bytes());
    key.update([0]);
    key.update(&stamp);
    let cached = directory.join(format!("{:x}.sha256", key.finalize()));
    match fs::read(&cached) {
        Ok(bytes) => {
            let digest = bytes
                .try_into()
                .map_err(|_| error(format!("invalid tool digest cache: {}", cached.display())))?;
            return Ok((digest, false));
        }
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {}
        Err(failure) => {
            return Err(error(format!(
                "cannot read tool digest cache {}: {failure}",
                cached.display()
            )));
        }
    }
    let mut digest = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let read = io(file.read(&mut buffer))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    if stamp != file_stamp(&io(file.metadata())?) || stamp != file_stamp(&io(fs::metadata(&path))?)
    {
        return Err(error(format!(
            "toolchain file changed while hashing {}; retry the build",
            path.display()
        )));
    }
    let digest: [u8; 32] = digest.finalize().into();
    let work = WorkDir::in_dir(directory)?;
    let staged = work.path.join("digest");
    io(fs::write(&staged, digest))?;
    io(fs::rename(staged, cached))?;
    Ok((digest, true))
}

#[cfg(test)]
#[path = "../tests/support/cache.rs"]
mod tests;
