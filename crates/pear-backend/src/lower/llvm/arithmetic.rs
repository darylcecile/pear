use super::*;
use llvm_sys::LLVMRealPredicate::*;

impl Gen<'_> {
    unsafe fn signed_operand(&self, tag: LLVMValueRef, value: LLVMValueRef) -> LLVMValueRef {
        unsafe {
            let b = self.builder;
            let int = LLVMConstInt(self.ty(Ty::Int), 2, 0);
            let nat = LLVMConstInt(self.ty(Ty::Int), 3, 0);
            let zero = LLVMConstNull(self.ty(Ty::Wide));
            let fits = LLVMBuildICmp(b, LLVMIntSGE, value, zero, EMPTY);
            let natural = LLVMBuildICmp(b, LLVMIntEQ, tag, nat, EMPTY);
            let integer = LLVMBuildICmp(b, LLVMIntEQ, tag, int, EMPTY);
            LLVMBuildOr(b, integer, LLVMBuildAnd(b, natural, fits, EMPTY), EMPTY)
        }
    }

    // Use plain IEEE operations. Nonfinite results and unordered comparisons
    // must still take the runtime's checked path.
    unsafe fn floating(
        &self,
        kind: i64,
        left: LLVMValueRef,
        right: LLVMValueRef,
        slow: LLVMBasicBlockRef,
    ) -> LLVMValueRef {
        unsafe {
            let b = self.builder;
            let double = LLVMDoubleTypeInContext(self.context);
            let wide = self.ty(Ty::Wide);
            let l = LLVMBuildBitCast(b, left, double, EMPTY);
            let r = LLVMBuildBitCast(b, right, double, EMPTY);
            let (valid, bits) = if kind >= 6 {
                let preds = [
                    LLVMRealOEQ,
                    LLVMRealONE,
                    LLVMRealOLT,
                    LLVMRealOLE,
                    LLVMRealOGT,
                    LLVMRealOGE,
                ];
                let cmp = LLVMBuildFCmp(b, preds[kind as usize - 6], l, r, EMPTY);
                (
                    LLVMBuildFCmp(b, LLVMRealORD, l, r, EMPTY),
                    LLVMBuildZExt(b, cmp, wide, EMPTY),
                )
            } else {
                let value = match kind {
                    0 => LLVMBuildFAdd(b, l, r, EMPTY),
                    1 => LLVMBuildFSub(b, l, r, EMPTY),
                    _ => LLVMBuildFMul(b, l, r, EMPTY),
                };
                let bits = LLVMBuildBitCast(b, value, wide, EMPTY);
                let exponent = LLVMConstInt(wide, f64::INFINITY.to_bits(), 0);
                let masked = LLVMBuildAnd(b, bits, exponent, EMPTY);
                (LLVMBuildICmp(b, LLVMIntNE, masked, exponent, EMPTY), bits)
            };
            let success = LLVMAppendBasicBlockInContext(self.context, self.function, EMPTY);
            LLVMBuildCondBr(b, valid, success, slow);
            LLVMPositionBuilderAtEnd(b, success);
            bits
        }
    }

    // Enter LLVM integer division only after both poison cases are excluded.
    pub(super) unsafe fn arithmetic(
        &mut self,
        dst: Slot,
        kind: i64,
        left: &Arg,
        right: &Arg,
    ) -> Result<()> {
        let (Arg::Slot(x), Arg::Slot(y)) = (left, right) else {
            return Err(error("scalar operands must have storage"));
        };
        unsafe {
            let b = self.builder;
            let append = || LLVMAppendBasicBlockInContext(self.context, self.function, EMPTY);
            let slow = append();
            let done = append();
            let a = self.arg(left)?;
            let c = self.arg(right)?;
            let l = LLVMBuildExtractValue(b, a, 2, EMPTY);
            let r = LLVMBuildExtractValue(b, c, 2, EMPTY);
            let lt = LLVMBuildExtractValue(b, a, 0, EMPTY);
            let rt = LLVMBuildExtractValue(b, c, 0, EMPTY);
            if matches!(kind, 0..=4 | 6..=11) {
                let float = !matches!(kind, 3 | 4);
                // First handle Nat/Nat. Then a pair that fits in Int can
                // use signed operations, even if one operand is a Nat.
                for signed in [false, true] {
                    let ok = append();
                    let other = if !signed || float { append() } else { slow };
                    let tag = if signed { 2 } else { 3 };
                    let mut test = if signed {
                        LLVMBuildAnd(
                            b,
                            self.signed_operand(lt, l),
                            self.signed_operand(rt, r),
                            EMPTY,
                        )
                    } else {
                        let expected = LLVMConstInt(self.ty(Ty::Int), tag, 0);
                        LLVMBuildAnd(
                            b,
                            LLVMBuildICmp(b, LLVMIntEQ, lt, expected, EMPTY),
                            LLVMBuildICmp(b, LLVMIntEQ, rt, expected, EMPTY),
                            EMPTY,
                        )
                    };
                    if matches!(kind, 3 | 4) {
                        test = LLVMBuildAnd(b, test, LLVMBuildIsNotNull(b, r, EMPTY), EMPTY);
                        if signed {
                            let min = LLVMConstInt(self.ty(Ty::Wide), 1 << 63, 0);
                            let minus_one = LLVMConstAllOnes(self.ty(Ty::Wide));
                            let valid = LLVMBuildOr(
                                b,
                                LLVMBuildICmp(b, LLVMIntNE, l, min, EMPTY),
                                LLVMBuildICmp(b, LLVMIntNE, r, minus_one, EMPTY),
                                EMPTY,
                            );
                            test = LLVMBuildAnd(b, test, valid, EMPTY);
                        }
                    }
                    LLVMBuildCondBr(b, test, ok, other);
                    LLVMPositionBuilderAtEnd(b, ok);
                    let value = match (kind, signed) {
                        (0..=2, _) => {
                            let operation = ["add", "sub", "mul"][kind as usize];
                            let sign = if signed { "s" } else { "u" };
                            let name = format!("llvm.{sign}{operation}.with.overflow.i64");
                            let wide = self.ty(Ty::Wide);
                            let mut fields = [wide, LLVMInt1TypeInContext(self.context)];
                            let pair =
                                LLVMStructTypeInContext(self.context, fields.as_mut_ptr(), 2, 0);
                            let ty = LLVMFunctionType(pair, [wide, wide].as_mut_ptr(), 2, 0);
                            let fun = self.named(&name, ty)?;
                            let result = LLVMBuildCall2(b, ty, fun, [l, r].as_mut_ptr(), 2, EMPTY);
                            let success = append();
                            LLVMBuildCondBr(
                                b,
                                LLVMBuildExtractValue(b, result, 1, EMPTY),
                                slow,
                                success,
                            );
                            LLVMPositionBuilderAtEnd(b, success);
                            LLVMBuildExtractValue(b, result, 0, EMPTY)
                        }
                        (3, true) => LLVMBuildSDiv(b, l, r, EMPTY),
                        (3, false) => LLVMBuildUDiv(b, l, r, EMPTY),
                        (4, true) => LLVMBuildSRem(b, l, r, EMPTY),
                        (4, false) => LLVMBuildURem(b, l, r, EMPTY),
                        _ => {
                            let preds = if signed {
                                [
                                    LLVMIntEQ, LLVMIntNE, LLVMIntSLT, LLVMIntSLE, LLVMIntSGT,
                                    LLVMIntSGE,
                                ]
                            } else {
                                [
                                    LLVMIntEQ, LLVMIntNE, LLVMIntULT, LLVMIntULE, LLVMIntUGT,
                                    LLVMIntUGE,
                                ]
                            };
                            let cmp = LLVMBuildICmp(b, preds[kind as usize - 6], l, r, EMPTY);
                            LLVMBuildZExt(b, cmp, self.ty(Ty::Wide), EMPTY)
                        }
                    };
                    let tag = if kind >= 6 { 1 } else { tag as i32 };
                    let result =
                        LLVMBuildInsertValue(b, self.arg(&Arg::Scalar(tag, 0))?, value, 2, EMPTY);
                    LLVMBuildStore(b, result, self.slots[dst]);
                    LLVMBuildBr(b, done);
                    LLVMPositionBuilderAtEnd(b, other);
                }
                if float {
                    let expected = LLVMConstInt(self.ty(Ty::Int), 4, 0);
                    let pair = LLVMBuildAnd(
                        b,
                        LLVMBuildICmp(b, LLVMIntEQ, lt, expected, EMPTY),
                        LLVMBuildICmp(b, LLVMIntEQ, rt, expected, EMPTY),
                        EMPTY,
                    );
                    let ok = append();
                    LLVMBuildCondBr(b, pair, ok, slow);
                    LLVMPositionBuilderAtEnd(b, ok);
                    let value = self.floating(kind, l, r, slow);
                    let tag = if kind >= 6 { 1 } else { 4 };
                    let result =
                        LLVMBuildInsertValue(b, self.arg(&Arg::Scalar(tag, 0))?, value, 2, EMPTY);
                    LLVMBuildStore(b, result, self.slots[dst]);
                    LLVMBuildBr(b, done);
                    LLVMPositionBuilderAtEnd(b, slow);
                }
            } else {
                LLVMBuildBr(b, slow);
                LLVMPositionBuilderAtEnd(b, slow);
            }
            let op = LLVMConstInt(self.ty(Ty::Int), kind as u64, 0);
            self.call(
                "pear_ir_operate_scalar",
                Ty::Void,
                &mut [
                    self.params[0],
                    op,
                    self.slots[*x],
                    self.slots[*y],
                    self.slots[dst],
                ],
            )?;
            LLVMBuildBr(b, done);
            LLVMPositionBuilderAtEnd(b, done);
        }
        Ok(())
    }
}
