//! Own LLVM allocations up to the point where ORC or the IR linker takes them.
use crate::{Result, error, toolchain::path_cstring};
use llvm_sys::{
    LLVMDiagnosticSeverity::LLVMDSError,
    analysis::{LLVMVerifierFailureAction::LLVMReturnStatusAction, LLVMVerifyModule},
    bit_reader::LLVMParseBitcodeInContext2,
    bit_writer::LLVMWriteBitcodeToFile,
    core::*,
    error::{LLVMDisposeErrorMessage, LLVMErrorRef, LLVMGetErrorMessage},
    linker::LLVMLinkModules2,
    orc2::*,
    prelude::*,
    target::*,
    target_machine::*,
    transforms::pass_builder::*,
};
use pear_core::contracts::{BuildOptions, Target};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
    ptr,
    sync::OnceLock,
};

pub(crate) fn llvm_error(failure: LLVMErrorRef) -> Result<()> {
    if failure.is_null() {
        return Ok(());
    }
    unsafe {
        let message = LLVMGetErrorMessage(failure);
        let text = CStr::from_ptr(message).to_string_lossy().into_owned();
        LLVMDisposeErrorMessage(message);
        Err(error(text))
    }
}

fn check(stage: &str, call: impl FnOnce(*mut *mut c_char) -> LLVMBool) -> Result<()> {
    let mut message = ptr::null_mut();
    let status = call(&mut message);
    let detail = if message.is_null() {
        String::new()
    } else {
        unsafe {
            let text = CStr::from_ptr(message).to_string_lossy().into_owned();
            LLVMDisposeMessage(message);
            text
        }
    };
    if status != 0 {
        return Err(error(format!("LLVM {stage} failed: {detail}")));
    }
    Ok(())
}

pub(crate) fn initialize() -> Result<()> {
    static INITIALIZED: OnceLock<bool> = OnceLock::new();
    if !INITIALIZED.get_or_init(|| unsafe {
        LLVMInitializeWebAssemblyTargetInfo();
        LLVMInitializeWebAssemblyTarget();
        LLVMInitializeWebAssemblyTargetMC();
        LLVMInitializeWebAssemblyAsmPrinter();
        LLVM_InitializeNativeTarget() == 0 && LLVM_InitializeNativeAsmPrinter() == 0
    }) {
        return Err(error("LLVM cannot initialize the native target"));
    }
    Ok(())
}

pub(crate) struct Machine {
    raw: LLVMTargetMachineRef,
    pub triple: CString,
    passes: &'static CStr,
}

impl Machine {
    pub fn new(options: &BuildOptions) -> Result<Self> {
        use LLVMCodeGenOptLevel::*;
        initialize()?;
        let wasm = options.target == Target::Wasm;
        let triple = if wasm {
            c"wasm32-unknown-wasi".to_owned()
        } else {
            unsafe {
                let host = LLVMGetDefaultTargetTriple();
                let triple = CStr::from_ptr(host).to_owned();
                LLVMDisposeMessage(host);
                triple
            }
        };
        let (level, passes) = match options.optimize {
            0 => (LLVMCodeGenLevelNone, c"default<O0>"),
            1 => (LLVMCodeGenLevelLess, c"default<O1>"),
            2 => (LLVMCodeGenLevelDefault, c"default<O2>"),
            _ => (LLVMCodeGenLevelAggressive, c"default<O3>"),
        };
        let reloc = if wasm {
            LLVMRelocMode::LLVMRelocStatic
        } else {
            LLVMRelocMode::LLVMRelocPIC
        };
        let mut target = ptr::null_mut();
        check("target selection", |msg| unsafe {
            LLVMGetTargetFromTriple(triple.as_ptr(), &mut target, msg)
        })?;
        let raw = unsafe {
            LLVMCreateTargetMachine(
                target,
                triple.as_ptr(),
                c"generic".as_ptr(),
                c"".as_ptr(),
                level,
                reloc,
                LLVMCodeModel::LLVMCodeModelDefault,
            )
        };
        if raw.is_null() {
            return Err(error(format!(
                "cannot create LLVM target machine for {triple:?}"
            )));
        }
        Ok(Self {
            raw,
            triple,
            passes,
        })
    }

    pub fn module<'a>(&self, context: &'a Context, name: &str) -> Result<Module<'a>> {
        let name = CString::new(name).map_err(|_| error("LLVM module name contains NUL"))?;
        unsafe {
            let raw = LLVMModuleCreateWithNameInContext(name.as_ptr(), context.raw());
            LLVMSetTarget(raw, self.triple.as_ptr());
            let layout = LLVMCreateTargetDataLayout(self.raw);
            LLVMSetModuleDataLayout(raw, layout);
            LLVMDisposeTargetData(layout);
            Ok(Module { raw, context })
        }
    }

    pub fn optimize(&self, module: &Module) -> Result<()> {
        // Match Clang's Darwin arm64 frame records so the linker can use compact unwind.
        if self.triple.as_bytes().starts_with(b"arm64-apple-") {
            unsafe {
                let mut function = LLVMGetFirstFunction(module.raw);
                while !function.is_null() {
                    if LLVMIsDeclaration(function) == 0 {
                        LLVMAddTargetDependentFunctionAttr(
                            function,
                            c"frame-pointer".as_ptr(),
                            c"non-leaf".as_ptr(),
                        );
                    }
                    function = LLVMGetNextFunction(function);
                }
            }
        }
        module.verify("verification before optimization")?;
        unsafe {
            let options = LLVMCreatePassBuilderOptions();
            let failure = LLVMRunPasses(module.raw, self.passes.as_ptr(), self.raw, options);
            LLVMDisposePassBuilderOptions(options);
            llvm_error(failure)?;
        }
        module.verify("verification after optimization")
    }

    pub fn object(&self, module: &Module, path: &Path) -> Result<()> {
        let path = path_cstring(path)?;
        // Code generation mutates its input. Retain the optimized IR for program.ll.
        let copy = unsafe { LLVMCloneModule(module.raw) };
        let result = check("object emission", |msg| unsafe {
            LLVMTargetMachineEmitToFile(
                self.raw,
                copy,
                path.as_ptr(),
                LLVMCodeGenFileType::LLVMObjectFile,
                msg,
            )
        });
        unsafe { LLVMDisposeModule(copy) };
        result
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        unsafe { LLVMDisposeTargetMachine(self.raw) };
    }
}

pub(crate) struct Context(LLVMOrcThreadSafeContextRef);

impl Context {
    pub fn new() -> Self {
        Self(unsafe { LLVMOrcCreateNewThreadSafeContext() })
    }

    fn raw(&self) -> LLVMContextRef {
        unsafe { LLVMOrcThreadSafeContextGetContext(self.0) }
    }

    // LLVM's default handler can terminate the process on linker and bitcode errors.
    // These operations are synchronous and run before the context transfers to ORC.
    fn diagnose(&self, stage: &str, call: impl FnOnce() -> LLVMBool) -> Result<()> {
        extern "C" fn capture(info: LLVMDiagnosticInfoRef, user: *mut c_void) {
            unsafe {
                if LLVMGetDiagInfoSeverity(info) == LLVMDSError {
                    let message = LLVMGetDiagInfoDescription(info);
                    (*user.cast::<String>()).push_str(&CStr::from_ptr(message).to_string_lossy());
                    LLVMDisposeMessage(message);
                }
            }
        }
        let mut detail = String::new();
        let user = (&mut detail as *mut String).cast();
        unsafe { LLVMContextSetDiagnosticHandler(self.raw(), Some(capture), user) };
        let status = call();
        unsafe { LLVMContextSetDiagnosticHandler(self.raw(), None, ptr::null_mut()) };
        if status != 0 || !detail.is_empty() {
            return Err(error(format!("LLVM {stage} failed: {detail}")));
        }
        Ok(())
    }

    pub fn read(&self, path: &Path) -> Result<Module<'_>> {
        let path = path_cstring(path)?;
        let mut buffer = ptr::null_mut();
        check("cache read", |msg| unsafe {
            LLVMCreateMemoryBufferWithContentsOfFile(path.as_ptr(), &mut buffer, msg)
        })?;
        let mut raw = ptr::null_mut();
        let parsed = self.diagnose("bitcode parse", || unsafe {
            LLVMParseBitcodeInContext2(self.raw(), buffer, &mut raw)
        });
        unsafe { LLVMDisposeMemoryBuffer(buffer) };
        parsed?;
        let module = Module { raw, context: self };
        module.verify("verification of cached module")?;
        Ok(module)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe { LLVMOrcDisposeThreadSafeContext(self.0) };
    }
}

pub(crate) struct Module<'a> {
    pub raw: LLVMModuleRef,
    context: &'a Context,
}

impl Module<'_> {
    pub fn verify(&self, stage: &str) -> Result<()> {
        check(stage, |msg| unsafe {
            LLVMVerifyModule(self.raw, LLVMReturnStatusAction, msg)
        })
    }

    pub fn write_bitcode(&self, path: &Path) -> Result<()> {
        let path = path_cstring(path)?;
        if unsafe { LLVMWriteBitcodeToFile(self.raw, path.as_ptr()) } != 0 {
            return Err(error(format!("cannot write LLVM bitcode to {path:?}")));
        }
        Ok(())
    }

    pub fn write_ir(&self, path: &Path) -> Result<()> {
        let path = path_cstring(path)?;
        check("IR output", |msg| unsafe {
            LLVMPrintModuleToFile(self.raw, path.as_ptr(), msg)
        })
    }

    fn into_raw(self) -> LLVMModuleRef {
        let raw = self.raw;
        std::mem::forget(self);
        raw
    }

    pub fn link(&mut self, source: Module) -> Result<()> {
        if self.context.0 != source.context.0 {
            return Err(error("cannot link LLVM modules from different contexts"));
        }
        self.context.diagnose("program IR link", || unsafe {
            LLVMLinkModules2(self.raw, source.into_raw())
        })
    }

    pub fn into_thread_safe(self) -> LLVMOrcThreadSafeModuleRef {
        let context = self.context.0;
        unsafe { LLVMOrcCreateNewThreadSafeModule(self.into_raw(), context) }
    }
}

impl Drop for Module<'_> {
    fn drop(&mut self) {
        unsafe { LLVMDisposeModule(self.raw) };
    }
}
