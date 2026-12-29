//! Source locations refer to the checked Pear files, not the compiler cache.
use llvm_sys::{
    LLVMModuleFlagBehavior::LLVMModuleFlagBehaviorWarning, core::*, debuginfo::*, prelude::*,
};
use pear_core::Span;
use std::ptr;

pub(crate) struct DebugInfo {
    builder: LLVMDIBuilderRef,
    context: LLVMContextRef,
    scope: LLVMMetadataRef,
}

impl DebugInfo {
    pub unsafe fn new(module: LLVMModuleRef, enabled: bool) -> Self {
        unsafe {
            let context = LLVMGetModuleContext(module);
            let mut builder = ptr::null_mut();
            if enabled {
                builder = LLVMCreateDIBuilder(module);
                if LLVMGetModuleDebugMetadataVersion(module) == 0 {
                    for (key, value) in [
                        (c"Debug Info Version", LLVMDebugMetadataVersion()),
                        (c"Dwarf Version", 4),
                    ] {
                        let value = LLVMConstInt(LLVMInt32TypeInContext(context), value.into(), 0);
                        LLVMAddModuleFlag(
                            module,
                            LLVMModuleFlagBehaviorWarning,
                            key.as_ptr(),
                            key.to_bytes().len(),
                            LLVMValueAsMetadata(value),
                        );
                    }
                }
            }
            Self {
                builder,
                context,
                scope: ptr::null_mut(),
            }
        }
    }

    pub unsafe fn function(&mut self, function: LLVMValueRef, name: &str, span: &Span) {
        if self.builder.is_null() {
            return;
        }
        unsafe {
            let path = &span.file;
            let directory = std::env::current_dir().unwrap_or_default();
            let directory = directory.as_os_str().as_encoded_bytes();
            let file = LLVMDIBuilderCreateFile(
                self.builder,
                path.as_ptr().cast(),
                path.len(),
                directory.as_ptr().cast(),
                directory.len(),
            );
            if self.scope.is_null() {
                // Pear has no DWARF language code. Use the runtime's C ABI and emit line tables.
                LLVMDIBuilderCreateCompileUnit(
                    self.builder,
                    LLVMDWARFSourceLanguage::LLVMDWARFSourceLanguageC,
                    file,
                    c"Pear".as_ptr(),
                    4,
                    0,
                    c"".as_ptr(),
                    0,
                    0,
                    c"".as_ptr(),
                    0,
                    LLVMDWARFEmissionKind::LLVMDWARFEmissionKindLineTablesOnly,
                    0,
                    0,
                    0,
                    c"".as_ptr(),
                    0,
                    c"".as_ptr(),
                    0,
                );
            }
            let ty = LLVMDIBuilderCreateSubroutineType(
                self.builder,
                file,
                ptr::null_mut(),
                0,
                LLVMDIFlagZero,
            );
            let mut length = 0;
            let symbol = LLVMGetValueName2(function, &mut length);
            let line = span.start.line as u32;
            self.scope = LLVMDIBuilderCreateFunction(
                self.builder,
                file,
                name.as_ptr().cast(),
                name.len(),
                symbol,
                length,
                file,
                line,
                ty,
                0,
                1,
                line,
                LLVMDIFlagZero,
                0,
            );
            LLVMSetSubprogram(function, self.scope);
        }
    }

    pub unsafe fn location(&self, builder: LLVMBuilderRef, span: &Span) {
        if self.scope.is_null() {
            return;
        }
        unsafe {
            let location = LLVMDIBuilderCreateDebugLocation(
                self.context,
                span.start.line as u32,
                span.start.column as u32,
                self.scope,
                ptr::null_mut(),
            );
            LLVMSetCurrentDebugLocation2(builder, location);
        }
    }
}

impl Drop for DebugInfo {
    fn drop(&mut self) {
        if !self.builder.is_null() {
            unsafe {
                LLVMDIBuilderFinalize(self.builder);
                LLVMDisposeDIBuilder(self.builder);
            }
        }
    }
}
