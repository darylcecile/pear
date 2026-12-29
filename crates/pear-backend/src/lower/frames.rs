//! Emit the second entry for calls that can return control to a task worker.
//! The synchronous entry and its cleanup graph stay intact.
use super::Gen;
use crate::{
    Result, error,
    lower::{
        ir::{Arg, Code, Op, Slot, Terminator, Ty},
        pauses::{Pause, pause},
    },
};
use llvm_sys::{
    LLVMIntPredicate, LLVMLinkage,
    core::*,
    prelude::*,
    target::{LLVMABISizeOfType, LLVMGetModuleDataLayout},
};
use std::{collections::BTreeSet, ptr};

fn read(live: &mut BTreeSet<Slot>, arg: &Arg) {
    if let Arg::Slot(slot) | Arg::Addr(slot) = arg {
        live.insert(*slot);
    }
}

/// A poll resumes *before* its call, so it needs both its inputs and every
/// value used on the continuation. The result is defined only on completion.
fn spills(body: &Code) -> BTreeSet<Slot> {
    let mut entries = vec![BTreeSet::new(); body.blocks.len()];
    let mut saved = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for (index, block) in body.blocks.iter().enumerate().rev() {
            let mut live = BTreeSet::new();
            match &block.term {
                Terminator::Jump(to) => live.extend(&entries[*to]),
                Terminator::Branch(test, yes, no) => {
                    live.extend(&entries[*yes]);
                    live.extend(&entries[*no]);
                    read(&mut live, test);
                }
                Terminator::Return(value) => read(&mut live, value),
                Terminator::Unreachable => {}
            }
            for op in block.ops.iter().rev() {
                if let Some(dst) = op.dst() {
                    live.remove(&dst);
                }
                op.for_args(|arg| read(&mut live, arg));
                match op {
                    Op::Call { name, .. } if pause(name).is_some() => saved.extend(&live),
                    // An address stored as a value can outlive the slot's
                    // last direct use. Never let it point into a worker stack.
                    Op::Set {
                        value: Arg::Addr(slot),
                        ..
                    }
                    | Op::Insert {
                        value: Arg::Addr(slot),
                        ..
                    }
                    | Op::Store {
                        value: Arg::Addr(slot),
                        ..
                    } => {
                        saved.insert(*slot);
                    }
                    _ => {}
                }
            }
            if live != entries[index] {
                entries[index] = live;
                changed = true;
            }
        }
    }
    saved
}

struct Frame {
    dispatch: LLVMValueRef,
    state: LLVMValueRef,
    result: LLVMValueRef,
    pending: LLVMBasicBlockRef,
    next: u32,
}

impl Frame {
    unsafe fn begin(ir: &mut Gen<'_>, body: &Code) -> Result<(Self, u64)> {
        unsafe {
            let b = ir.builder;
            let int = ir.ty(Ty::Int);
            let saved = spills(body);
            let mut fields = vec![int, ir.ty(Ty::Ptr)];
            fields.extend(saved.iter().map(|&slot| ir.ty(body.slots[slot])));
            let count =
                u32::try_from(fields.len()).map_err(|_| error("task frame is too large"))?;
            let layout = LLVMStructTypeInContext(ir.context, fields.as_mut_ptr(), count, 0);
            let size = LLVMABISizeOfType(LLVMGetModuleDataLayout(ir.module), layout);
            if LLVMGetIntTypeWidth(ir.ty(Ty::Size)) == 32 && size > u32::MAX as u64 {
                return Err(error("task frame exceeds the target size limit"));
            }
            let block = || LLVMAppendBasicBlockInContext(ir.context, ir.function, c"".as_ptr());
            let field = |index| {
                LLVMBuildStructGEP2(b, layout, LLVMGetParam(ir.function, 1), index, c"".as_ptr())
            };
            LLVMPositionBuilderAtEnd(b, block());
            let state = field(0);
            let result = field(1);
            let mut next = 2;
            for (index, ty) in body.slots.iter().enumerate() {
                let address = if saved.contains(&index) {
                    let address = field(next);
                    next += 1;
                    address
                } else {
                    LLVMBuildAlloca(b, ir.ty(*ty), c"".as_ptr())
                };
                ir.slots.push(address);
            }
            ir.blocks = body.blocks.iter().map(|_| block()).collect();
            let pending = block();
            let invalid = block();
            let pc = LLVMBuildLoad2(b, int, state, c"pc".as_ptr());
            let dispatch = LLVMBuildSwitch(b, pc, invalid, 0);
            LLVMAddCase(dispatch, LLVMConstNull(int), ir.blocks[0]);
            LLVMPositionBuilderAtEnd(b, pending);
            LLVMBuildRet(b, LLVMConstNull(int));
            LLVMPositionBuilderAtEnd(b, invalid);
            let message = ir.text("invalid task continuation");
            ir.call("pear_fail", Ty::Void, &mut [ir.params[0], message])?;
            LLVMBuildStore(
                b,
                LLVMConstNull(ir.ty(Ty::Ptr)),
                LLVMGetParam(ir.function, 4),
            );
            LLVMBuildRet(b, LLVMConstInt(int, 1, 0));
            Ok((
                Self {
                    dispatch,
                    state,
                    result,
                    pending,
                    next: 0,
                },
                size,
            ))
        }
    }

    unsafe fn step(&mut self, ir: &mut Gen<'_>, op: &Op) -> Result<()> {
        unsafe {
            if matches!(op, Op::Indirect { .. }) {
                return Err(error(
                    "a task must call function values through pear_invoke",
                ));
            }
            let Op::Call { name, dst, args } = op else {
                return ir.op(op);
            };
            if name.ends_with("_d") || name == "pear_resolve_direct" {
                return Err(error(format!("direct call in task entry: {name}")));
            }
            let Some(kind) = pause(name) else {
                return ir.op(op);
            };
            let b = ir.builder;
            let int = ir.ty(Ty::Int);
            let ready = LLVMAppendBasicBlockInContext(ir.context, ir.function, c"ready".as_ptr());
            let (status, resume) = match kind {
                // A budget yield completes the checkpoint. In contrast, an
                // incomplete wait must poll the same operation again.
                Pause::Budget => (ir.call("pear_budget", Ty::Int, &mut [ir.params[0]])?, ready),
                Pause::Value(poll) | Pause::Cleanup(poll) => {
                    let retry =
                        LLVMAppendBasicBlockInContext(ir.context, ir.function, c"poll".as_ptr());
                    LLVMBuildBr(b, retry);
                    LLVMPositionBuilderAtEnd(b, retry);
                    let mut inputs = Vec::new();
                    if name == "pear_frame_free" {
                        inputs.push(ir.params[0]);
                    }
                    for arg in args {
                        inputs.push(ir.arg(arg)?);
                    }
                    if matches!(kind, Pause::Value(_)) {
                        inputs.push(self.result);
                    }
                    (ir.call(poll, Ty::Int, &mut inputs)?, retry)
                }
            };
            self.next = self
                .next
                .checked_add(1)
                .ok_or_else(|| error("too many task continuations"))?;
            let id = LLVMConstInt(int, self.next.into(), 0);
            LLVMAddCase(self.dispatch, id, resume);
            LLVMBuildStore(b, id, self.state);
            let complete = LLVMBuildICmp(
                b,
                LLVMIntPredicate::LLVMIntNE,
                status,
                LLVMConstNull(int),
                c"".as_ptr(),
            );
            LLVMBuildCondBr(b, complete, ready, self.pending);
            LLVMPositionBuilderAtEnd(b, ready);
            match kind {
                Pause::Budget => ir.op(op)?,
                Pause::Value(_) => {
                    let dst = dst.ok_or_else(|| error(format!("missing result for {name}")))?;
                    let output = LLVMBuildLoad2(b, ir.ty(Ty::Ptr), self.result, c"".as_ptr());
                    LLVMBuildStore(b, output, ir.slots[dst]);
                }
                Pause::Cleanup(_) => {}
            }
            Ok(())
        }
    }
}

unsafe fn declare(ir: &Gen<'_>, symbol: &str, result: Ty, params: &[Ty]) -> Result<LLVMValueRef> {
    unsafe {
        let mut args: Vec<_> = params.iter().map(|t| ir.ty(*t)).collect();
        ir.named(symbol, ir.function_type(result, &mut args))
    }
}

pub(super) unsafe fn emit(ir: &mut Gen<'_>, name: &str, symbol: &str, body: &Code) -> Result<()> {
    use Ty::*;
    if body.params != [Ptr, Size, Ptr] || body.result != Ptr {
        return Err(error(format!("invalid resume ABI for {name}")));
    }
    unsafe {
        let entry = format!("{symbol}_resume");
        let resume = declare(ir, &entry, Int, &[Ptr, Ptr, Size, Ptr, Ptr])?;
        LLVMSetLinkage(resume, LLVMLinkage::LLVMInternalLinkage);
        ir.function = resume;
        ir.params = [0, 2, 3].map(|index| LLVMGetParam(resume, index)).into();
        ir.debug.function(resume, &entry, &body.span);
        ir.debug.location(ir.builder, &body.span);
        let (mut frame, size) = Frame::begin(ir, body)?;
        for (index, block) in body.blocks.iter().enumerate() {
            LLVMPositionBuilderAtEnd(ir.builder, ir.blocks[index]);
            for op in &block.ops {
                frame.step(ir, op)?;
            }
            if let Terminator::Return(value) = &block.term {
                LLVMBuildStore(ir.builder, ir.arg(value)?, LLVMGetParam(resume, 4));
                LLVMBuildRet(ir.builder, LLVMConstInt(ir.ty(Int), 1, 0));
            } else {
                ir.terminate(&block.term)?;
            }
        }
        LLVMSetCurrentDebugLocation2(ir.builder, ptr::null_mut());
        let register = declare(ir, &format!("{symbol}_async"), Void, &[Ptr])?;
        let block = LLVMAppendBasicBlockInContext(ir.context, register, c"".as_ptr());
        LLVMPositionBuilderAtEnd(ir.builder, block);
        let args = &mut [
            LLVMGetParam(register, 0),
            ir.text(name),
            LLVMConstInt(ir.ty(Size), size, 0),
            resume,
            LLVMConstNull(ir.ty(Ptr)),
        ];
        ir.call("pear_register_async", Void, args)?;
        LLVMBuildRetVoid(ir.builder);
    }
    Ok(())
}
