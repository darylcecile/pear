//! Validate typed control flow before handing any block to LLVM.
use super::{
    ir::{Arg, Bin, Code, Op, Slot, Terminator, Tuple, Ty},
    pauses::{Pause, pause},
};
use crate::{Result, error};
use std::collections::{BTreeMap, VecDeque};

fn field(ty: Ty, indices: &[u32]) -> Option<Ty> {
    match (ty, indices) {
        (Ty::Scalar, [0 | 1]) | (Ty::Record(_), [1]) => Some(Ty::Int),
        (Ty::Scalar, [2]) => Some(Ty::Wide),
        (Ty::Record(n), [0, i, rest @ ..]) if (*i as usize) < n => {
            if rest.is_empty() {
                Some(Ty::Scalar)
            } else {
                field(Ty::Scalar, rest)
            }
        }
        (Ty::Array(Tuple::Ui, n), [i, 0]) if (*i as usize) < n => Some(Ty::Ptr),
        (Ty::Array(Tuple::Ui, n), [i, 1]) if (*i as usize) < n => Some(Ty::Scalar),
        _ => None,
    }
}

fn typed(code: &Code, op: &Op) -> bool {
    match op {
        Op::Set { dst, value } => code.slots[*dst] == code.ty(value),
        Op::Binary {
            kind,
            dst,
            left,
            right,
        } => {
            let ty = code.ty(left);
            let integer = matches!(ty, Ty::Int | Ty::Size | Ty::Wide);
            ty == code.ty(right)
                && match kind {
                    Bin::Add => integer && code.slots[*dst] == ty,
                    _ => (integer || ty == Ty::Ptr) && code.slots[*dst] == Ty::Int,
                }
        }
        Op::Scalar {
            left, right, dst, ..
        } => {
            code.ty(left) == Ty::Scalar
                && code.ty(right) == Ty::Scalar
                && code.slots[*dst] == Ty::Scalar
        }
        Op::Extract { value, fields, dst } => {
            field(code.ty(value), fields) == Some(code.slots[*dst])
        }
        Op::Insert { dst, value, fields } => {
            let ty = field(code.slots[*dst], fields);
            ty == Some(code.ty(value))
                || (ty == Some(Ty::Wide) && matches!(code.ty(value), Ty::Int | Ty::Size))
        }
        Op::Load { ptr, index, .. } | Op::Store { ptr, index, .. } => {
            code.ty(ptr) == Ty::Ptr && matches!(code.ty(index), Ty::Size | Ty::Wide | Ty::Int)
        }
        Op::Indirect { callee, .. } => code.ty(callee) == Ty::Ptr,
        Op::Call { name, dst, .. } => match pause(name) {
            Some(Pause::Value(_)) => dst.is_some_and(|s| code.slots[s] == Ty::Ptr),
            Some(Pause::Budget) => dst.is_some_and(|s| code.slots[s] == Ty::Int),
            Some(Pause::Cleanup(_)) => dst.is_none(),
            None => true,
        },
        Op::Location(_) => true,
    }
}

fn shape(code: &Code) -> Result<()> {
    if code.blocks.is_empty() || code.slots.contains(&Ty::Void) {
        return Err(error("invalid entry block or void slot"));
    }
    let valid = |arg: &Arg| match arg {
        Arg::Slot(s) | Arg::Addr(s) => *s < code.slots.len(),
        Arg::Param(i) => *i < code.params.len(),
        Arg::Zero(Ty::Void) => false,
        _ => true,
    };
    let target = |to: usize| to < code.blocks.len();
    for block in &code.blocks {
        let correct = match &block.term {
            Terminator::Jump(to) => target(*to),
            Terminator::Branch(test, yes, no) => {
                valid(test)
                    && matches!(code.ty(test), Ty::Int | Ty::Ptr | Ty::Size | Ty::Wide)
                    && target(*yes)
                    && target(*no)
            }
            Terminator::Return(value) => {
                valid(value) && (code.result == Ty::Void || code.ty(value) == code.result)
            }
            Terminator::Unreachable => true,
        };
        if !correct {
            return Err(error(format!("invalid block exit: {:?}", block.term)));
        }
        for op in &block.ops {
            let mut correct = op.dst().is_none_or(|s| s < code.slots.len());
            op.for_args(|arg| correct &= valid(arg));
            if !correct {
                return Err(error(format!("invalid slot or parameter in {op:?}")));
            }
            if !typed(code, op) {
                return Err(error(format!("incompatible operands in {op:?}")));
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
struct State {
    defined: Vec<bool>,
    cleanup: BTreeMap<Slot, &'static str>,
}

impl State {
    // A read needs a definition on every incoming edge. Cleanup is required
    // if even one edge can still own the frame.
    fn merge(&mut self, incoming: &Self) -> bool {
        let mut changed = false;
        for (old, new) in self.defined.iter_mut().zip(&incoming.defined) {
            changed |= *old && !new;
            *old &= *new;
        }
        let before = self.cleanup.len();
        self.cleanup.extend(&incoming.cleanup);
        changed || self.cleanup.len() != before
    }

    fn missing(&self, arg: &Arg) -> Option<Slot> {
        match arg {
            Arg::Slot(s) | Arg::Addr(s) if !self.defined[*s] => Some(*s),
            _ => None,
        }
    }

    fn step(&mut self, op: &Op) -> Result<()> {
        let mut missing = None;
        op.for_args(|arg| missing = missing.or_else(|| self.missing(arg)));
        if let Some(s) = missing {
            return Err(error(format!("uninitialized or moved slot {s} in {op:?}")));
        }
        if let Some(s) = op.dst() {
            if let Some(release) = self.cleanup.get(&s) {
                return Err(error(format!("overwriting slot {s} before {release}")));
            }
            self.defined[s] = true;
        }
        if let Op::Call { name, args, dst } = op {
            match (name.as_str(), args.as_slice()) {
                ("pear_frame_new" | "pear_scope_enter" | "pear_provide", _) => {
                    let slot =
                        dst.ok_or_else(|| error(format!("missing destination for {name}")))?;
                    let release = match name.as_str() {
                        "pear_frame_new" => "pear_frame_free",
                        "pear_scope_enter" => "pear_scope_leave",
                        _ => "pear_end_provide",
                    };
                    self.cleanup.insert(slot, release);
                }
                ("pear_frame_free", [Arg::Slot(s)])
                | ("pear_scope_leave" | "pear_end_provide", [_, Arg::Slot(s)]) => {
                    if let Some(expected) = self.cleanup.remove(s)
                        && expected != name
                    {
                        return Err(error(format!("expected {expected} for slot {s}")));
                    }
                    self.defined[*s] = false;
                }
                ("pear_frame_take", [_, Arg::Slot(s)]) => self.defined[*s] = false,
                _ => {}
            }
        }
        Ok(())
    }
}

fn dataflow(code: &Code) -> Result<()> {
    let mut states = vec![None; code.blocks.len()];
    states[0] = Some(State {
        defined: vec![false; code.slots.len()],
        cleanup: BTreeMap::new(),
    });
    let mut pending = VecDeque::from([0]);
    while let Some(index) = pending.pop_front() {
        let block = &code.blocks[index];
        let mut state = states[index]
            .clone()
            .expect("queued block has an input state");
        for op in &block.ops {
            state.step(op)?;
        }
        let mut follow = |to: usize, state: &State| {
            let changed = match &mut states[to] {
                Some(current) => current.merge(state),
                slot @ None => {
                    *slot = Some(state.clone());
                    true
                }
            };
            if changed {
                pending.push_back(to);
            }
        };
        match &block.term {
            Terminator::Jump(to) => follow(*to, &state),
            Terminator::Return(value) | Terminator::Branch(value, ..)
                if state.missing(value).is_some() =>
            {
                return Err(error(format!(
                    "uninitialized or moved value at exit of block {index}"
                )));
            }
            Terminator::Branch(test, yes, no) => {
                follow(*yes, &state);
                // A null group or provider was never entered on this edge.
                if let Arg::Slot(s) = test {
                    state.cleanup.remove(s);
                }
                follow(*no, &state);
            }
            Terminator::Return(_) if !state.cleanup.is_empty() => {
                return Err(error(format!(
                    "return without cleanup for slots {:?}",
                    state.cleanup
                )));
            }
            Terminator::Return(_) => {}
            Terminator::Unreachable => return Err(error(format!("unterminated block {index}"))),
        }
    }
    Ok(())
}

pub(super) fn verify(code: &Code) -> Result<()> {
    shape(code)
        .and_then(|()| dataflow(code))
        .map_err(|mut diagnostics| {
            for diagnostic in &mut diagnostics {
                diagnostic.span = code.span.clone();
            }
            diagnostics
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lower::ir::{CTX, EXIT, Graph};

    #[test]
    fn check_join_paths_before_codegen() {
        let mut graph = Graph::new(vec![Ty::Ptr, Ty::Int], Ty::Ptr, Default::default());
        let frame = graph.ptr("pear_frame_new", vec![CTX]);
        let value = graph.ptr("pear_unit", vec![]);
        let owner = graph.ptr("pear_frame_track", vec![frame.clone(), value]);
        graph.branch(Arg::Param(1), false, EXIT);
        let moved = graph.ptr("pear_frame_take", vec![frame.clone(), owner.clone()]);
        graph.void("pear_drop", vec![CTX, moved]);
        graph.join(EXIT);
        graph.void("pear_frame_free", vec![frame]);
        graph.end(Terminator::Return(Arg::Null));
        let mut code = graph.finish().unwrap();
        let rejects = |code: &Code, message: &str| {
            let diagnostic = &verify(code).unwrap_err()[0];
            assert!(diagnostic.message.contains(message), "{diagnostic}");
        };
        code.blocks[EXIT].term = Terminator::Return(owner);
        rejects(&code, "moved");
        code.blocks[EXIT].term = Terminator::Jump(code.blocks.len());
        rejects(&code, "invalid block exit");
        code.blocks[EXIT].term = Terminator::Return(Arg::Null);
        code.blocks[EXIT].ops.clear();
        rejects(&code, "return without cleanup");
    }
}
