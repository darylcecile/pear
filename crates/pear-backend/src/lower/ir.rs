//! Target-independent, typed control flow shared by direct and resumable entries.
use super::*;
use pear_core::Span;

pub(super) type Slot = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ty {
    Void,
    Ptr,
    Int,
    Size,
    Wide,
    Scalar,
    Record(usize),
    Array(Tuple, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tuple {
    Ptr,
    Ui,
    Record(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Arg {
    Slot(Slot),
    Addr(Slot),
    Param(usize),
    Str(String),
    Global(String),
    Null,
    Int(i64),
    Size(usize),
    Wide(u64),
    Scalar(i32, u64),
    Zero(Ty),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Bin {
    Eq,
    Ne,
    Lt,
    SignedLt,
    Add,
}

#[derive(Clone, Debug)]
pub(super) enum Op {
    Set {
        dst: Slot,
        value: Arg,
    },
    Call {
        dst: Option<Slot>,
        name: String,
        args: Vec<Arg>,
    },
    Indirect {
        dst: Slot,
        callee: Arg,
        args: Vec<Arg>,
    },
    Binary {
        dst: Slot,
        kind: Bin,
        left: Arg,
        right: Arg,
    },
    Scalar {
        dst: Slot,
        kind: i64,
        left: Arg,
        right: Arg,
    },
    Extract {
        dst: Slot,
        value: Arg,
        fields: Vec<u32>,
    },
    Insert {
        dst: Slot,
        value: Arg,
        fields: Vec<u32>,
    },
    Load {
        dst: Slot,
        ptr: Arg,
        index: Arg,
    },
    Store {
        ptr: Arg,
        index: Arg,
        value: Arg,
    },
    Location(Span),
}

impl Op {
    pub fn dst(&self) -> Option<Slot> {
        match self {
            Self::Set { dst, .. }
            | Self::Indirect { dst, .. }
            | Self::Binary { dst, .. }
            | Self::Scalar { dst, .. }
            | Self::Extract { dst, .. }
            | Self::Insert { dst, .. }
            | Self::Load { dst, .. } => Some(*dst),
            Self::Call { dst, .. } => *dst,
            Self::Store { .. } | Self::Location(_) => None,
        }
    }

    pub fn for_args(&self, mut visit: impl FnMut(&Arg)) {
        match self {
            Self::Set { value, .. } | Self::Extract { value, .. } => visit(value),
            Self::Insert { dst, value, .. } => {
                visit(&Arg::Slot(*dst));
                visit(value);
            }
            Self::Call { args, .. } => args.iter().for_each(visit),
            Self::Indirect { callee, args, .. } => {
                visit(callee);
                args.iter().for_each(visit);
            }
            Self::Binary { left, right, .. } | Self::Scalar { left, right, .. } => {
                visit(left);
                visit(right);
            }
            Self::Load { ptr, index, .. } => {
                visit(ptr);
                visit(index);
            }
            Self::Store { ptr, index, value } => {
                visit(ptr);
                visit(index);
                visit(value);
            }
            Self::Location(_) => {}
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Terminator {
    Jump(usize),
    Branch(Arg, usize, usize),
    Return(Arg),
    Unreachable,
}

#[derive(Clone, Debug)]
pub(super) struct BasicBlock {
    pub ops: Vec<Op>,
    pub term: Terminator,
}

#[derive(Clone, Debug)]
pub(super) struct Code {
    pub params: Vec<Ty>,
    pub result: Ty,
    pub slots: Vec<Ty>,
    pub blocks: Vec<BasicBlock>,
    pub span: Span,
}

impl Code {
    pub fn write_key(&self, key: &mut String, debug: bool) {
        write!(key, "{:?}:{:?}:{:?}", self.params, self.result, self.slots).unwrap();
        if debug {
            write!(key, "{:?}", self.span).unwrap();
        }
        for block in &self.blocks {
            for op in &block.ops {
                if debug || !matches!(op, Op::Location(_)) {
                    write!(key, "{op:?};").unwrap();
                }
            }
            write!(key, "{:?};", block.term).unwrap();
        }
    }

    pub fn ty(&self, arg: &Arg) -> Ty {
        match *arg {
            Arg::Slot(i) => self.slots[i],
            Arg::Param(i) => self.params[i],
            Arg::Int(_) => Ty::Int,
            Arg::Size(_) => Ty::Size,
            Arg::Wide(_) => Ty::Wide,
            Arg::Scalar(..) => Ty::Scalar,
            Arg::Zero(ty) => ty,
            _ => Ty::Ptr,
        }
    }

    pub fn calls(&self) -> impl Iterator<Item = (&str, &[Arg])> {
        self.blocks
            .iter()
            .flat_map(|b| &b.ops)
            .filter_map(|op| match op {
                Op::Call { name, args, .. } => Some((name.as_str(), args.as_slice())),
                _ => None,
            })
    }
}

pub(super) const CTX: Arg = Arg::Param(0);
pub(super) const EXIT: usize = 1;

pub(super) struct Graph {
    pub code: Code,
    current: usize,
    projections: BTreeMap<Slot, (usize, Op)>,
    revision: usize,
}

impl Graph {
    pub fn new(params: Vec<Ty>, result: Ty, span: Span) -> Self {
        let mut graph = Self {
            code: Code {
                params,
                result,
                slots: vec![],
                blocks: vec![],
                span,
            },
            current: 0,
            projections: BTreeMap::new(),
            revision: 0,
        };
        graph.block();
        graph.block();
        graph
    }

    pub fn slot(&mut self, ty: Ty) -> Slot {
        let slot = self.code.slots.len();
        self.code.slots.push(ty);
        slot
    }
    pub fn saved(&mut self, value: Arg) -> Slot {
        let slot = self.slot(self.code.ty(&value));
        self.set(slot, value);
        slot
    }
    pub fn nullable(&mut self) -> Slot {
        let dst = self.slot(Ty::Ptr);
        self.code.blocks[0].ops.insert(
            0,
            Op::Set {
                dst,
                value: Arg::Null,
            },
        );
        dst
    }
    pub fn address(&mut self, value: Arg) -> Arg {
        match value {
            Arg::Slot(i) => Arg::Addr(i),
            _ => Arg::Addr(self.saved(value)),
        }
    }
    pub fn op(&mut self, op: Op) {
        if !self.projections.is_empty() {
            op.for_args(|arg| self.refresh(arg));
        }
        self.code.blocks[self.current].ops.push(op);
    }
    // A field, index or global lookup borrows storage that a call or loop body
    // can replace. Replay only the lookup, not the receiver or index expression.
    pub fn project(&mut self, name: &str, args: Vec<Arg>) -> Arg {
        let dst = self.slot(Ty::Ptr);
        let read = Op::Call {
            dst: Some(dst),
            name: name.into(),
            args,
        };
        self.op(read.clone());
        self.guard();
        self.projections.insert(dst, (self.revision, read));
        Arg::Slot(dst)
    }
    pub fn invalidate_places(&mut self) {
        self.revision += 1;
    }
    pub fn refresh(&mut self, arg: &Arg) {
        if let Arg::Slot(slot) = arg
            && let Some((revision, read)) = self.projections.get_mut(slot)
            && *revision != self.revision
        {
            *revision = self.revision;
            let read = read.clone();
            self.op(read);
            self.guard();
        }
    }
    pub fn block(&mut self) -> usize {
        let block = self.code.blocks.len();
        self.code.blocks.push(BasicBlock {
            ops: vec![],
            term: Terminator::Unreachable,
        });
        block
    }
    pub fn start(&mut self, block: usize) {
        self.current = block;
    }
    pub fn end(&mut self, term: Terminator) {
        self.code.blocks[self.current].term = term;
    }
    pub fn jump(&mut self, block: usize) {
        self.end(Terminator::Jump(block));
    }
    pub fn leave(&mut self, block: usize) {
        self.jump(block);
        self.current = self.block();
    }
    pub fn split(&mut self, condition: Arg, yes: usize, no: usize) {
        self.end(Terminator::Branch(condition, yes, no));
    }
    pub fn branch(&mut self, condition: Arg, when: bool, target: usize) {
        let cont = self.block();
        let (yes, no) = if when { (target, cont) } else { (cont, target) };
        self.split(condition, yes, no);
        self.start(cont);
    }
    pub fn unless(&mut self, condition: Arg) -> usize {
        let done = self.block();
        self.branch(condition, true, done);
        done
    }
    pub fn join(&mut self, block: usize) {
        self.jump(block);
        self.start(block);
    }
    pub fn set(&mut self, dst: Slot, value: Arg) {
        self.op(Op::Set { dst, value });
    }
    pub fn extract(&mut self, ty: Ty, value: Arg, fields: &[u32]) -> Arg {
        let dst = self.slot(ty);
        self.op(Op::Extract {
            dst,
            value,
            fields: fields.into(),
        });
        Arg::Slot(dst)
    }
    pub fn insert(&mut self, dst: Slot, value: Arg, fields: &[u32]) {
        self.op(Op::Insert {
            dst,
            value,
            fields: fields.into(),
        });
    }
    pub fn load(&mut self, ty: Ty, ptr: Arg, index: Arg) -> Arg {
        let dst = self.slot(ty);
        self.op(Op::Load { dst, ptr, index });
        Arg::Slot(dst)
    }
    pub fn binary(&mut self, kind: Bin, left: Arg, right: Arg) -> Arg {
        let ty = if matches!(kind, Bin::Add) {
            self.code.ty(&left)
        } else {
            Ty::Int
        };
        let dst = self.slot(ty);
        self.op(Op::Binary {
            dst,
            kind,
            left,
            right,
        });
        Arg::Slot(dst)
    }
    pub fn array(&mut self, values: &[Arg]) -> Arg {
        if values.is_empty() {
            return Arg::Null;
        }
        let slot = self.saved(Arg::Zero(Ty::Array(Tuple::Ptr, values.len())));
        for (i, value) in values.iter().enumerate() {
            self.op(Op::Store {
                ptr: Arg::Addr(slot),
                index: Arg::Size(i),
                value: value.clone(),
            });
        }
        Arg::Addr(slot)
    }
    pub fn names(&mut self, values: &[String]) -> Arg {
        self.array(&values.iter().cloned().map(Arg::Str).collect::<Vec<_>>())
    }
    pub fn invoke(&mut self, ty: Ty, name: &str, args: Vec<Arg>) -> Arg {
        let dst = self.slot(ty);
        self.op(Op::Call {
            dst: Some(dst),
            name: name.into(),
            args,
        });
        Arg::Slot(dst)
    }
    pub fn void(&mut self, name: &str, args: Vec<Arg>) {
        self.op(Op::Call {
            dst: None,
            name: name.into(),
            args,
        });
    }
    pub fn ptr(&mut self, name: &str, args: Vec<Arg>) -> Arg {
        self.invoke(Ty::Ptr, name, args)
    }
    pub fn int(&mut self, name: &str, args: Vec<Arg>) -> Arg {
        self.invoke(Ty::Int, name, args)
    }
    pub fn scalar_call(&mut self, name: &str, mut args: Vec<Arg>) -> Arg {
        let slot = self.saved(Arg::Zero(Ty::Scalar));
        args.push(Arg::Addr(slot));
        self.void(name, args);
        Arg::Slot(slot)
    }
    pub fn guard(&mut self) {
        let failed = self.int("pear_context_failed", vec![CTX]);
        self.branch(failed, true, EXIT);
    }
    pub fn fail(&mut self, message: &str) {
        self.void("pear_fail", vec![CTX, Arg::Str(message.into())]);
        self.jump(EXIT);
    }
    pub fn finish(self) -> Result<Code> {
        super::check::verify(&self.code)?;
        Ok(self.code)
    }
}
