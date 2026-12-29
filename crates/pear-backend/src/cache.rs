use crate::{
    DESKTOP_RUNTIME_FILES, RUNTIME_FILES, Result, WorkDir, entry, error, execute, io,
    llvm::{Context, Machine, Module},
    lower::{Function, Lowered, Part},
    runtime_dir, toolchain,
};
use pear_core::contracts::{BuildOptions, Target, Toolchain};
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
    machine: Machine,
}

impl Cache {
    pub fn with_scheduler(mut self, scheduler: Option<&Path>) -> Result<Self> {
        if let Some(path) = scheduler {
            self.identity
                .update(tool_digest(path, &self.root.join("tool-digests-v1"))?.0);
        }
        Ok(self)
    }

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
        let machine = Machine::new(options)?;
        let mut identity = b"pear-direct-llvm-cache-v3\0".to_vec();
        identity.extend(machine.triple.as_bytes_with_nul());
        let (mut major, mut minor, mut patch) = (0, 0, 0);
        unsafe { llvm_sys::core::LLVMGetVersion(&mut major, &mut minor, &mut patch) };
        identity.extend(format!("LLVM {major}.{minor}.{patch}\0").bytes());
        identity.extend(tool_digest(&io(std::env::current_exe())?, &digests)?.0);
        if options.debug {
            identity.extend(io(std::env::current_dir())?.as_os_str().as_encoded_bytes());
            identity.push(0);
        }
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
            machine,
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

    fn unit_key(&self, program: &Lowered, unit: Option<(&Function, Part)>) -> String {
        let Some((function, part)) = unit else {
            // Registration depends on the exported interface, not on each function body.
            let mut registrations = Sha256::new();
            for function in program.functions.values() {
                for value in [&function.name, &function.symbol, &function.modes] {
                    registrations.update(value.as_bytes());
                    registrations.update([0]);
                }
                registrations.update([function.resumable() as u8, function.infallible() as u8]);
            }
            return self.key(&format!("{:x}", registrations.finalize()), "entry", "");
        };
        let target = match self.options.target {
            Target::Jit => "jit",
            Target::Native => "native",
            Target::Wasm => "wasm",
        };
        let dependency = program
            .dependencies
            .get(&format!("code:{}:{target}", function.name));
        let body = format!(
            "{}\0{}\0{}\0{}",
            function.symbol,
            function.modes,
            function.resumable(),
            function.fingerprint(self.options.debug)
        );
        let kind = match part {
            Part::Full => "function",
            Part::Direct => "function-direct",
            Part::Wrapper => "function-wrapper",
        };
        self.key(&body, kind, dependency.map_or("", String::as_str))
    }

    fn unit<'a>(
        &self,
        context: &'a Context,
        program: &Lowered,
        unit: Option<(&Function, Part)>,
        key: &str,
        work: &Path,
    ) -> Result<Module<'a>> {
        let path = self.root.join(format!("{key}.bc"));
        if path.is_file() {
            return context.read(&path);
        }
        let name = unit.map_or("pear.bootstrap", |(f, _)| &f.name);
        let module = self.machine.module(context, name)?;
        unsafe {
            match unit {
                Some((function, part)) => function.emit(module.raw, self.options.debug, part)?,
                None => entry::emit(program, module.raw, self.options.target)?,
            }
        }
        self.machine.optimize(&module)?;
        let staged = work.join(format!("{key}.bc"));
        module.write_bitcode(&staged)?;
        io(fs::rename(staged, path))?;
        Ok(module)
    }

    pub fn jit_module<'a>(
        &self,
        context: &'a Context,
        program: &Lowered,
        unit: Option<(&Function, Part)>,
        work: &Path,
    ) -> Result<Module<'a>> {
        let key = self.unit_key(program, unit);
        self.unit(context, program, unit, &key, work)
    }

    pub fn objects(&self, program: &Lowered, work: &Path, ir: &Path) -> Result<Vec<PathBuf>> {
        let context = Context::new();
        let mut linked = self.machine.module(&context, "program")?;
        let mut objects = Vec::new();
        let functions = program.functions.values().map(|f| Some((f, Part::Full)));
        for unit in functions.chain([None]) {
            let key = self.unit_key(program, unit);
            let module = self.unit(&context, program, unit, &key, work)?;
            let object = self.root.join(format!("{key}.o"));
            if !object.is_file() {
                let staged = work.join(format!("{key}.o"));
                self.machine.object(&module, &staged)?;
                io(fs::rename(staged, &object))?;
            }
            objects.push(object);
            linked.link(module)?;
        }
        linked.verify("verification of linked program")?;
        linked.write_ir(ir)?;
        Ok(objects)
    }

    /// Clang only sees the runtime translation unit, never Pear functions.
    pub fn runtime(&self, flags: &[String], work: &Path) -> Result<(PathBuf, bool)> {
        let source = runtime_dir().join("pear_runtime.c");
        let extension = if self.options.target == Target::Jit {
            "bc"
        } else {
            "o"
        };
        let key = self.key(&source.to_string_lossy(), "runtime", &flags.join("\0"));
        let artifact = self.root.join(format!("{key}.{extension}"));
        if artifact.is_file() {
            return Ok((artifact, false));
        }
        let staged_output = work.join(format!("{key}.{extension}"));
        let mut command = toolchain::clang(&self.tools, &self.options);
        if self.options.target == Target::Jit {
            command.arg("-emit-llvm");
        } else if self.options.target == Target::Native {
            // The command links its runtime directly. Native adapters receive callbacks.
            command.arg("-fvisibility=hidden");
        }
        execute(
            command
                .args(flags)
                .arg("-c")
                .arg(source)
                .arg("-o")
                .arg(&staged_output),
        )?;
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
