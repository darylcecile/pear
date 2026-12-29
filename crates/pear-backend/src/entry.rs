//! Process entry and the lazy ORC bootstrap share the same runtime registrations.
use crate::{Result, error, lower::Lowered};
use llvm_sys::{
    LLVMIntPredicate::LLVMIntSGT,
    core::*,
    prelude::*,
    target::{LLVMGetModuleDataLayout, LLVMIntPtrTypeInContext},
};
use pear_core::contracts::Target;
use std::ffi::{CStr, CString};

struct Entry {
    module: LLVMModuleRef,
    builder: LLVMBuilderRef,
    ptr: LLVMTypeRef,
    size: LLVMTypeRef,
    int: LLVMTypeRef,
    void: LLVMTypeRef,
}

pub(crate) unsafe fn emit(program: &Lowered, module: LLVMModuleRef, target: Target) -> Result<()> {
    unsafe {
        let context = LLVMGetModuleContext(module);
        let entry = Entry {
            module,
            builder: LLVMCreateBuilderInContext(context),
            ptr: LLVMPointerTypeInContext(context, 0),
            size: LLVMIntPtrTypeInContext(context, LLVMGetModuleDataLayout(module)),
            int: LLVMInt32TypeInContext(context),
            void: LLVMVoidTypeInContext(context),
        };
        match target {
            Target::Jit => entry.bootstrap(program),
            Target::Native => entry.main(program, c"main"),
            // The WASI command CRT calls this symbol for a two-argument main.
            Target::Wasm => entry.main(program, c"__main_argc_argv"),
        }
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        unsafe { LLVMDisposeBuilder(self.builder) };
    }
}

impl Entry {
    fn declare(&self, name: &CStr, ret: LLVMTypeRef, params: &mut [LLVMTypeRef]) -> LLVMValueRef {
        unsafe {
            let existing = LLVMGetNamedFunction(self.module, name.as_ptr());
            if !existing.is_null() {
                return existing;
            }
            let ty = LLVMFunctionType(ret, params.as_mut_ptr(), params.len() as u32, 0);
            LLVMAddFunction(self.module, name.as_ptr(), ty)
        }
    }

    fn call(&self, name: &CStr, ret: LLVMTypeRef, args: &mut [LLVMValueRef]) -> LLVMValueRef {
        unsafe {
            let mut types: Vec<_> = args.iter().map(|v| LLVMTypeOf(*v)).collect();
            let function = self.declare(name, ret, &mut types);
            LLVMBuildCall2(
                self.builder,
                LLVMGlobalGetValueType(function),
                function,
                args.as_mut_ptr(),
                args.len() as u32,
                c"".as_ptr(),
            )
        }
    }

    fn block(&self, function: LLVMValueRef, name: &CStr) -> LLVMBasicBlockRef {
        unsafe {
            LLVMAppendBasicBlockInContext(
                LLVMGetModuleContext(self.module),
                function,
                name.as_ptr(),
            )
        }
    }

    fn string(&self, text: &str) -> Result<LLVMValueRef> {
        let text = CString::new(text).map_err(|_| error("a runtime registration contains NUL"))?;
        Ok(unsafe { LLVMBuildGlobalString(self.builder, text.as_ptr(), c"".as_ptr()) })
    }

    fn registrations(&self, program: &Lowered, ctx: LLVMValueRef, lazy: bool) -> Result<()> {
        let null = unsafe { LLVMConstNull(self.ptr) };
        for function in program.functions.values() {
            let name = self.string(&function.name)?;
            let modes = self.string(&function.modes)?;
            let address = if lazy {
                null
            } else {
                let symbol = CString::new(function.symbol.as_str())
                    .map_err(|_| error("invalid function symbol"))?;
                self.declare(&symbol, self.ptr, &mut [self.ptr, self.size, self.ptr])
            };
            self.call(
                c"pear_register",
                self.void,
                &mut [ctx, name, address, modes],
            );
            if function.infallible() {
                self.call(c"pear_register_infallible", self.void, &mut [ctx, name]);
            }
            if !function.resumable() {
                continue;
            }
            if lazy {
                let zero = unsafe { LLVMConstNull(self.size) };
                self.call(
                    c"pear_register_async",
                    self.void,
                    &mut [ctx, name, zero, null, null],
                );
            } else {
                let symbol = CString::new(format!("{}_async", function.symbol))
                    .map_err(|_| error("invalid async symbol"))?;
                self.call(&symbol, self.void, &mut [ctx]);
            }
        }
        Ok(())
    }

    fn bootstrap(&self, program: &Lowered) -> Result<()> {
        let p = self.ptr;
        let function = self.declare(c"pear_bootstrap", p, &mut [p, p, p, p, p, self.size, p]);
        let start = self.block(function, c"entry");
        let setup = self.block(function, c"setup");
        let record = self.block(function, c"record");
        let done = self.block(function, c"done");
        let arg = |i| unsafe { LLVMGetParam(function, i) };
        unsafe {
            LLVMPositionBuilderAtEnd(self.builder, start);
            let ctx = self.call(c"pear_context_new_with_args", p, &mut [arg(5), arg(6)]);
            let missing = LLVMBuildIsNull(self.builder, ctx, c"".as_ptr());
            LLVMBuildCondBr(self.builder, missing, done, setup);
            LLVMPositionBuilderAtEnd(self.builder, setup);
            self.call(c"pear_set_output", self.void, &mut [ctx, arg(2), arg(3)]);
            self.registrations(program, ctx, true)?;
            self.call(c"pear_set_resolver", self.void, &mut [ctx, arg(0), arg(1)]);
            let recording = LLVMBuildIsNotNull(self.builder, arg(4), c"".as_ptr());
            LLVMBuildCondBr(self.builder, recording, record, done);
            LLVMPositionBuilderAtEnd(self.builder, record);
            self.call(c"pear_record_begin", self.void, &mut [ctx, arg(4)]);
            LLVMBuildBr(self.builder, done);
            LLVMPositionBuilderAtEnd(self.builder, done);
            LLVMBuildRet(self.builder, ctx);
        }
        Ok(())
    }

    fn main(&self, program: &Lowered, symbol: &CStr) -> Result<()> {
        let function = self.declare(symbol, self.int, &mut [self.int, self.ptr]);
        let start = self.block(function, c"entry");
        let missing = self.block(function, c"missing");
        let check = self.block(function, c"check");
        let failed = self.block(function, c"failed");
        let run = self.block(function, c"run");
        let b = self.builder;
        unsafe {
            LLVMPositionBuilderAtEnd(b, start);
            let null = LLVMConstNull(self.ptr);
            let zero = LLVMConstNull(self.size);
            let one = LLVMConstInt(self.int, 1, 0);
            let argc = LLVMGetParam(function, 0);
            let has_args = LLVMBuildICmp(b, LLVMIntSGT, argc, one, c"".as_ptr());
            let count = LLVMBuildSub(b, argc, one, c"".as_ptr());
            let count = LLVMBuildZExtOrBitCast(b, count, self.size, c"".as_ptr());
            let count = LLVMBuildSelect(b, has_args, count, zero, c"".as_ptr());
            let args = LLVMBuildGEP2(
                b,
                self.ptr,
                LLVMGetParam(function, 1),
                [one].as_mut_ptr(),
                1,
                c"".as_ptr(),
            );
            let args = LLVMBuildSelect(b, has_args, args, null, c"".as_ptr());
            let ctx = self.call(c"pear_context_new_with_args", self.ptr, &mut [count, args]);
            LLVMBuildCondBr(b, LLVMBuildIsNull(b, ctx, c"".as_ptr()), missing, check);
            LLVMPositionBuilderAtEnd(b, missing);
            LLVMBuildRet(b, self.call(c"pear_start_failure", self.int, &mut []));
            LLVMPositionBuilderAtEnd(b, check);
            let status = self.call(c"pear_context_failed", self.int, &mut [ctx]);
            LLVMBuildCondBr(b, LLVMBuildIsNull(b, status, c"".as_ptr()), run, failed);
            LLVMPositionBuilderAtEnd(b, failed);
            LLVMBuildRet(
                b,
                self.call(c"pear_finish", self.int, &mut [ctx, null, null]),
            );
            LLVMPositionBuilderAtEnd(b, run);
            self.registrations(program, ctx, false)?;
            let entry = self.string("__pear_entry")?;
            let output = self.call(c"pear_call", self.ptr, &mut [ctx, entry, zero, null]);
            LLVMBuildRet(
                b,
                self.call(c"pear_finish", self.int, &mut [ctx, output, null]),
            );
        }
        Ok(())
    }
}
