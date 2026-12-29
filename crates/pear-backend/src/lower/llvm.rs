//! Translate checked blocks to the pipeline's in-memory LLVM module.
use super::{ir::*, *};
use crate::debug::DebugInfo;
use llvm_sys::{LLVMIntPredicate::*, LLVMLinkage, core::*, prelude::*, target::*};
use std::{ffi::CString, ptr};

mod arithmetic;
#[path = "frames.rs"]
mod frames;

struct Gen<'a> {
    module: LLVMModuleRef,
    context: LLVMContextRef,
    builder: LLVMBuilderRef,
    slots: Vec<LLVMValueRef>,
    blocks: Vec<LLVMBasicBlockRef>,
    body: &'a Code,
    function: LLVMValueRef,
    params: Vec<LLVMValueRef>,
    error_buffer: Option<LLVMValueRef>,
    debug: &'a mut DebugInfo,
}

const EMPTY: *const std::ffi::c_char = c"".as_ptr();

impl Drop for Gen<'_> {
    fn drop(&mut self) {
        unsafe { LLVMDisposeBuilder(self.builder) }
    }
}

impl Function {
    /// The caller owns a live module with its target and data layout set.
    pub unsafe fn emit(&self, module: LLVMModuleRef, debug: bool, part: Part) -> Result<()> {
        unsafe {
            let mut debug = DebugInfo::new(module, debug);
            let direct = format!("{}_d", self.symbol);
            if part == Part::Wrapper {
                // Keep the ABI check when the body is in an earlier ORC module.
                let mut ir = Gen::new(module, &self.wrapper, &mut debug);
                ir.declare(&direct, &self.direct)?;
                return ir.define(&self.symbol, &self.name);
            }
            let mut ir = Gen::new(module, &self.direct, &mut debug);
            for (name, code) in &self.descriptors.helpers {
                let f = ir.declare(name, code)?;
                LLVMSetLinkage(f, LLVMLinkage::LLVMInternalLinkage);
            }
            ir.descriptors(&self.descriptors)?;
            ir.define(&direct, &self.name)?;
            drop(ir);
            if part == Part::Full {
                Gen::new(module, &self.wrapper, &mut debug).define(&self.symbol, &self.name)?;
            }
            for (name, code) in &self.descriptors.helpers {
                Gen::new(module, code, &mut debug).define(name, name)?;
            }
            if let Some(body) = &self.resume {
                let mut ir = Gen::new(module, body, &mut debug);
                frames::emit(&mut ir, &self.name, &self.symbol, body)?;
            }
        }
        Ok(())
    }
}

impl<'a> Gen<'a> {
    unsafe fn new(module: LLVMModuleRef, body: &'a Code, debug: &'a mut DebugInfo) -> Self {
        unsafe {
            let context = LLVMGetModuleContext(module);
            Self {
                module,
                context,
                builder: LLVMCreateBuilderInContext(context),
                slots: vec![],
                blocks: vec![],
                body,
                function: ptr::null_mut(),
                params: vec![],
                error_buffer: None,
                debug,
            }
        }
    }

    unsafe fn ty(&self, ty: Ty) -> LLVMTypeRef {
        unsafe {
            let structure = |fields: &mut [LLVMTypeRef]| {
                LLVMStructTypeInContext(self.context, fields.as_mut_ptr(), fields.len() as u32, 0)
            };
            match ty {
                Ty::Void => LLVMVoidTypeInContext(self.context),
                Ty::Ptr => LLVMPointerTypeInContext(self.context, 0),
                Ty::Int => LLVMInt32TypeInContext(self.context),
                Ty::Size => {
                    LLVMIntPtrTypeInContext(self.context, LLVMGetModuleDataLayout(self.module))
                }
                Ty::Wide => LLVMInt64TypeInContext(self.context),
                Ty::Scalar => {
                    structure(&mut [self.ty(Ty::Int), self.ty(Ty::Int), self.ty(Ty::Wide)])
                }
                Ty::Record(n) => structure(&mut [
                    LLVMArrayType2(self.ty(Ty::Scalar), n as u64),
                    self.ty(Ty::Int),
                ]),
                Ty::Array(tuple, n) => {
                    let el = match tuple {
                        Tuple::Ptr => self.ty(Ty::Ptr),
                        Tuple::Ui => structure(&mut [self.ty(Ty::Ptr), self.ty(Ty::Scalar)]),
                        Tuple::Record(n) => self.ty(Ty::Record(n)),
                    };
                    LLVMArrayType2(el, n as u64)
                }
            }
        }
    }

    unsafe fn function_type(&self, result: Ty, params: &mut [LLVMTypeRef]) -> LLVMTypeRef {
        unsafe { LLVMFunctionType(self.ty(result), params.as_mut_ptr(), params.len() as u32, 0) }
    }

    unsafe fn named(&self, name: &str, ty: LLVMTypeRef) -> Result<LLVMValueRef> {
        let name = CString::new(name).map_err(|_| error("invalid LLVM symbol"))?;
        unsafe {
            let f = LLVMGetNamedFunction(self.module, name.as_ptr());
            if f.is_null() {
                return Ok(LLVMAddFunction(self.module, name.as_ptr(), ty));
            }
            if LLVMGlobalGetValueType(f) != ty {
                return Err(error(format!("inconsistent call ABI for {name:?}")));
            }
            Ok(f)
        }
    }

    unsafe fn declare(&self, name: &str, code: &Code) -> Result<LLVMValueRef> {
        unsafe {
            let mut params = code.params.iter().map(|t| self.ty(*t)).collect::<Vec<_>>();
            self.named(name, self.function_type(code.result, &mut params))
        }
    }

    unsafe fn define(&mut self, name: &str, display: &str) -> Result<()> {
        unsafe {
            self.function = self.declare(name, self.body)?;
            self.params = (0..self.body.params.len())
                .map(|i| LLVMGetParam(self.function, i as u32))
                .collect();
            self.blocks = self
                .body
                .blocks
                .iter()
                .map(|_| LLVMAppendBasicBlockInContext(self.context, self.function, EMPTY))
                .collect();
            LLVMPositionBuilderAtEnd(self.builder, self.blocks[0]);
            self.debug.function(self.function, display, &self.body.span);
            self.debug.location(self.builder, &self.body.span);
            // Keep the address, not the error state. Each guard must see the
            // current byte after a call, including calls that run cleanup.
            let mut checks =
                self.body.blocks.iter().flat_map(|block| &block.ops).filter(
                    |op| matches!(op, Op::Call { name, .. } if name == "pear_context_failed"),
                );
            if checks.nth(1).is_some() {
                self.error_buffer =
                    Some(self.call("pear_context_error", Ty::Ptr, &mut [self.params[0]])?);
            }
            self.slots = self
                .body
                .slots
                .iter()
                .map(|ty| LLVMBuildAlloca(self.builder, self.ty(*ty), EMPTY))
                .collect();
            for (i, block) in self.body.blocks.iter().enumerate() {
                LLVMPositionBuilderAtEnd(self.builder, self.blocks[i]);
                for op in &block.ops {
                    self.op(op)?;
                }
                self.terminate(&block.term)?;
            }
        }
        Ok(())
    }

    unsafe fn call(
        &self,
        name: &str,
        result: Ty,
        args: &mut [LLVMValueRef],
    ) -> Result<LLVMValueRef> {
        unsafe {
            let mut types = args.iter().map(|v| LLVMTypeOf(*v)).collect::<Vec<_>>();
            let ty = self.function_type(result, &mut types);
            let f = self.named(name, ty)?;
            Ok(LLVMBuildCall2(
                self.builder,
                ty,
                f,
                args.as_mut_ptr(),
                args.len() as u32,
                EMPTY,
            ))
        }
    }

    unsafe fn constant(&self, value: LLVMValueRef) -> LLVMValueRef {
        unsafe {
            let global = LLVMAddGlobal(self.module, LLVMTypeOf(value), EMPTY);
            LLVMSetInitializer(global, value);
            LLVMSetLinkage(global, LLVMLinkage::LLVMPrivateLinkage);
            LLVMSetGlobalConstant(global, 1);
            LLVMSetUnnamedAddress(global, llvm_sys::LLVMUnnamedAddr::LLVMGlobalUnnamedAddr);
            global
        }
    }

    unsafe fn text(&self, text: &str) -> LLVMValueRef {
        unsafe {
            self.constant(LLVMConstStringInContext2(
                self.context,
                text.as_ptr().cast(),
                text.len(),
                0,
            ))
        }
    }

    unsafe fn descriptors(&mut self, schemas: &boundary::Descriptors) -> Result<()> {
        unsafe {
            let p = self.ty(Ty::Ptr);
            let null = LLVMConstNull(p);
            let mut types = [self.ty(Ty::Int), p, self.ty(Ty::Size), p, p, p, p];
            let ty = LLVMStructTypeInContext(self.context, types.as_mut_ptr(), 7, 0);
            for name in schemas.definitions.keys() {
                let name =
                    CString::new(name.as_str()).map_err(|_| error("invalid schema symbol"))?;
                let global = LLVMAddGlobal(self.module, ty, name.as_ptr());
                LLVMSetLinkage(global, LLVMLinkage::LLVMPrivateLinkage);
                LLVMSetGlobalConstant(global, 1);
            }
            for (name, d) in &schemas.definitions {
                let global = self.arg(&Arg::Global(name.clone()))?;
                let mut children = d
                    .children
                    .iter()
                    .map(|s| self.arg(&Arg::Global(s.clone())))
                    .collect::<Result<Vec<_>>>()?;
                let mut fields = d.fields.iter().map(|s| self.text(s)).collect::<Vec<_>>();
                let predicate = match &d.predicate {
                    Some(f) => self.arg(&Arg::Global(f.clone()))?,
                    None => null,
                };
                let destructor = match &d.destructor {
                    Some(f) => self.arg(&Arg::Global(f.clone()))?,
                    None => null,
                };
                let array = |values: &mut Vec<LLVMValueRef>| {
                    if values.is_empty() {
                        null
                    } else {
                        self.constant(LLVMConstArray2(p, values.as_mut_ptr(), values.len() as u64))
                    }
                };
                let mut data = [
                    LLVMConstInt(types[0], d.kind as u64, 0),
                    d.nominal.as_ref().map_or(null, |s| self.text(s)),
                    LLVMConstInt(types[2], children.len() as u64, 0),
                    array(&mut children),
                    array(&mut fields),
                    predicate,
                    destructor,
                ];
                LLVMSetInitializer(
                    global,
                    LLVMConstStructInContext(self.context, data.as_mut_ptr(), 7, 0),
                );
            }
        }
        Ok(())
    }

    unsafe fn arg(&self, arg: &Arg) -> Result<LLVMValueRef> {
        unsafe {
            Ok(match arg {
                Arg::Param(i) => self.params[*i],
                Arg::Slot(i) => LLVMBuildLoad2(
                    self.builder,
                    self.ty(self.body.slots[*i]),
                    self.slots[*i],
                    EMPTY,
                ),
                Arg::Addr(i) => self.slots[*i],
                Arg::Str(text) => self.text(text),
                Arg::Global(name) => {
                    let name =
                        CString::new(name.as_str()).map_err(|_| error("invalid global symbol"))?;
                    let mut global = LLVMGetNamedGlobal(self.module, name.as_ptr());
                    if global.is_null() {
                        global = LLVMGetNamedFunction(self.module, name.as_ptr());
                    }
                    if global.is_null() {
                        return Err(error(format!("missing LLVM global {name:?}")));
                    }
                    global
                }
                Arg::Null => LLVMConstNull(self.ty(Ty::Ptr)),
                Arg::Int(i) => LLVMConstInt(self.ty(Ty::Int), *i as u64, 0),
                Arg::Size(i) => LLVMConstInt(self.ty(Ty::Size), *i as u64, 0),
                Arg::Wide(i) => LLVMConstInt(self.ty(Ty::Wide), *i, 0),
                Arg::Zero(ty) => LLVMConstNull(self.ty(*ty)),
                Arg::Scalar(tag, bits) => {
                    let mut fields = [
                        LLVMConstInt(self.ty(Ty::Int), *tag as u64, 0),
                        LLVMConstNull(self.ty(Ty::Int)),
                        LLVMConstInt(self.ty(Ty::Wide), *bits, 0),
                    ];
                    LLVMConstStructInContext(self.context, fields.as_mut_ptr(), 3, 0)
                }
            })
        }
    }

    unsafe fn insert(
        &self,
        agg: LLVMValueRef,
        value: LLVMValueRef,
        fields: &[u32],
    ) -> LLVMValueRef {
        let Some((&index, rest)) = fields.split_first() else {
            return value;
        };
        unsafe {
            let child = LLVMBuildExtractValue(self.builder, agg, index, EMPTY);
            let value = self.insert(child, value, rest);
            LLVMBuildInsertValue(self.builder, agg, value, index, EMPTY)
        }
    }

    unsafe fn op(&mut self, op: &Op) -> Result<()> {
        use Op::*;
        unsafe {
            let b = self.builder;
            let value = match op {
                Location(span) => {
                    self.debug.location(b, span);
                    return Ok(());
                }
                Set { value, .. } => self.arg(value)?,
                Call { dst, name, args } => {
                    let result = dst.map_or(Ty::Void, |d| self.body.slots[d]);
                    let mut args = args
                        .iter()
                        .map(|arg| self.arg(arg))
                        .collect::<Result<Vec<_>>>()?;
                    match (name.as_str(), self.error_buffer) {
                        ("pear_resolve_direct", _) => self.resolve(&mut args)?,
                        ("pear_context_failed", Some(buffer)) if args == [self.params[0]] => {
                            let byte = LLVMInt8TypeInContext(self.context);
                            let first = LLVMBuildLoad2(b, byte, buffer, EMPTY);
                            let failed =
                                LLVMBuildICmp(b, LLVMIntNE, first, LLVMConstNull(byte), EMPTY);
                            LLVMBuildZExt(b, failed, self.ty(Ty::Int), EMPTY)
                        }
                        _ => self.call(name, result, &mut args)?,
                    }
                }
                Indirect { dst, callee, args } => {
                    let mut args = args
                        .iter()
                        .map(|arg| self.arg(arg))
                        .collect::<Result<Vec<_>>>()?;
                    let mut types = args.iter().map(|v| LLVMTypeOf(*v)).collect::<Vec<_>>();
                    let ty = self.function_type(self.body.slots[*dst], &mut types);
                    LLVMBuildCall2(
                        b,
                        ty,
                        self.arg(callee)?,
                        args.as_mut_ptr(),
                        args.len() as u32,
                        EMPTY,
                    )
                }
                Binary {
                    kind, left, right, ..
                } => {
                    let l = self.arg(left)?;
                    let r = self.arg(right)?;
                    match kind {
                        Bin::Add => LLVMBuildAdd(b, l, r, EMPTY),
                        _ => {
                            let pred = match kind {
                                Bin::Eq => LLVMIntEQ,
                                Bin::Ne => LLVMIntNE,
                                Bin::SignedLt => LLVMIntSLT,
                                _ => LLVMIntULT,
                            };
                            LLVMBuildZExt(
                                b,
                                LLVMBuildICmp(b, pred, l, r, EMPTY),
                                self.ty(Ty::Int),
                                EMPTY,
                            )
                        }
                    }
                }
                Scalar {
                    dst,
                    kind,
                    left,
                    right,
                } => return self.arithmetic(*dst, *kind, left, right),
                Extract { value, fields, .. } => {
                    let mut v = self.arg(value)?;
                    for i in fields {
                        v = LLVMBuildExtractValue(b, v, *i, EMPTY);
                    }
                    v
                }
                Insert { dst, value, fields } => {
                    let mut v = self.arg(value)?;
                    let aggregate = self.arg(&Arg::Slot(*dst))?;
                    if fields == &[2] && LLVMTypeOf(v) != self.ty(Ty::Wide) {
                        v = LLVMBuildZExt(b, v, self.ty(Ty::Wide), EMPTY);
                    }
                    self.insert(aggregate, v, fields)
                }
                Load { dst, ptr, index } => {
                    let ty = self.ty(self.body.slots[*dst]);
                    let address =
                        LLVMBuildGEP2(b, ty, self.arg(ptr)?, &mut self.arg(index)?, 1, EMPTY);
                    LLVMBuildLoad2(b, ty, address, EMPTY)
                }
                Store { ptr, index, value } => {
                    let v = self.arg(value)?;
                    let address = LLVMBuildGEP2(
                        b,
                        LLVMTypeOf(v),
                        self.arg(ptr)?,
                        &mut self.arg(index)?,
                        1,
                        EMPTY,
                    );
                    LLVMBuildStore(b, v, address);
                    return Ok(());
                }
            };
            if let Some(dst) = op.dst() {
                if LLVMTypeOf(value) != self.ty(self.body.slots[dst]) {
                    return Err(error(format!("invalid type for slot {dst}: {op:?}")));
                }
                LLVMBuildStore(b, value, self.slots[dst]);
            }
        }
        Ok(())
    }

    unsafe fn terminate(&mut self, term: &Terminator) -> Result<()> {
        unsafe {
            let b = self.builder;
            match term {
                Terminator::Jump(to) => LLVMBuildBr(b, self.blocks[*to]),
                Terminator::Branch(test, yes, no) => {
                    let test = self.arg(test)?;
                    let nonzero =
                        LLVMBuildICmp(b, LLVMIntNE, test, LLVMConstNull(LLVMTypeOf(test)), EMPTY);
                    LLVMBuildCondBr(b, nonzero, self.blocks[*yes], self.blocks[*no])
                }
                Terminator::Return(_) if self.body.result == Ty::Void => LLVMBuildRetVoid(b),
                Terminator::Return(value) => LLVMBuildRet(b, self.arg(value)?),
                Terminator::Unreachable => LLVMBuildUnreachable(b),
            };
        }
        Ok(())
    }

    // Each lazy call site publishes its resolved address only after ORC has finished.
    unsafe fn resolve(&self, args: &mut [LLVMValueRef]) -> Result<LLVMValueRef> {
        use llvm_sys::LLVMAtomicOrdering::*;
        unsafe {
            let b = self.builder;
            let ty = self.ty(Ty::Ptr);
            let align = LLVMABIAlignmentOfType(LLVMGetModuleDataLayout(self.module), ty);
            let slot = LLVMAddGlobal(self.module, ty, EMPTY);
            LLVMSetLinkage(slot, LLVMLinkage::LLVMInternalLinkage);
            LLVMSetInitializer(slot, LLVMConstNull(ty));
            let cached = LLVMBuildLoad2(b, ty, slot, EMPTY);
            LLVMSetOrdering(cached, LLVMAtomicOrderingAcquire);
            LLVMSetAlignment(cached, align);
            let start = LLVMGetInsertBlock(b);
            let resolve = LLVMAppendBasicBlockInContext(self.context, self.function, EMPTY);
            let done = LLVMAppendBasicBlockInContext(self.context, self.function, EMPTY);
            LLVMBuildCondBr(b, LLVMBuildIsNull(b, cached, EMPTY), resolve, done);
            LLVMPositionBuilderAtEnd(b, resolve);
            let fresh = self.call("pear_resolve_direct", Ty::Ptr, args)?;
            let store = LLVMBuildStore(b, fresh, slot);
            LLVMSetOrdering(store, LLVMAtomicOrderingRelease);
            LLVMSetAlignment(store, align);
            LLVMBuildBr(b, done);
            LLVMPositionBuilderAtEnd(b, done);
            let phi = LLVMBuildPhi(b, ty, EMPTY);
            LLVMAddIncoming(
                phi,
                [cached, fresh].as_mut_ptr(),
                [start, resolve].as_mut_ptr(),
                2,
            );
            Ok(phi)
        }
    }
}
