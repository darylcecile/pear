use crate::Span;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

/// Unique within a compiler process. Persist fingerprints, not these IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u64);

impl NodeId {
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Ownership {
    #[default]
    Ref,
    Mut,
    Take,
}

impl Ownership {
    pub fn parameter_prefix(self) -> &'static str {
        match self {
            Self::Ref => "",
            Self::Mut => "mut ",
            Self::Take => "take ",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeExpr {
    pub name: String,
    pub arguments: Vec<TypeExpr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<Box<FunctionTypeExpr>>,
    pub refinement: Option<Box<Expr>>,
    pub span: Span,
}

impl TypeExpr {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            arguments: vec![],
            function: None,
            refinement: None,
            span: Span::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunctionTypeExpr {
    pub parameters: Vec<(Ownership, TypeExpr)>,
    pub returns: TypeExpr,
    pub uses: Option<String>,
    pub fails: Option<TypeExpr>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub annotation: Option<TypeExpr>,
    pub mode: Ownership,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Argument {
    pub value: Expr,
    pub mode: Ownership,
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Literal {
    Unit,
    Bool(bool),
    Int(i64),
    Nat(u64),
    Float(f64),
    String(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expr {
    pub id: NodeId,
    pub span: Span,
    pub kind: ExprKind,
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self {
            id: NodeId::fresh(),
            span,
            kind,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ExprKind {
    Literal(Literal),
    Name(String),
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Set(Vec<Expr>),
    Unary {
        operator: String,
        operand: Box<Expr>,
    },
    Binary {
        left: Box<Expr>,
        operator: String,
        right: Box<Expr>,
    },
    CompareChain {
        operands: Vec<Expr>,
        operators: Vec<String>,
    },
    Call {
        callee: Box<Expr>,
        arguments: Vec<Argument>,
        type_arguments: Vec<TypeExpr>,
    },
    Member {
        value: Box<Expr>,
        name: String,
    },
    Index {
        value: Box<Expr>,
        index: Box<Expr>,
    },
    With {
        value: Box<Expr>,
        fields: Vec<(String, Expr)>,
    },
    Try(Box<Expr>),
    Spawn(Box<Expr>),
    Async(Box<Expr>),
    Await(Box<Expr>),
    Match {
        value: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    If {
        condition: Box<Expr>,
        then_block: Block,
        else_block: Option<Block>,
    },
    Lambda {
        parameters: Vec<Parameter>,
        body: Block,
        return_type: Option<TypeExpr>,
    },
    /// UI passed as an argument. View lowering removes this node before checking.
    ViewBlock(Block),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PatternKind {
    Name(String),
    Tuple(Vec<Pattern>),
    Variant {
        name: String,
        arguments: Vec<Pattern>,
    },
    Literal(Literal),
    Wildcard,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Block,
    pub guard: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stmt {
    pub id: NodeId,
    pub span: Span,
    pub kind: StmtKind,
}

impl Stmt {
    pub fn new(kind: StmtKind, span: Span) -> Self {
        Self {
            id: NodeId::fresh(),
            span,
            kind,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StmtKind {
    Expression(Expr),
    Binding {
        pattern: Pattern,
        value: Expr,
        annotation: Option<TypeExpr>,
        mutable: bool,
    },
    Assignment {
        target: Expr,
        value: Expr,
        operator: String,
    },
    Return(Option<Expr>),
    If {
        condition: Expr,
        then_block: Block,
        else_block: Option<Block>,
    },
    Repeat {
        count: Expr,
        body: Block,
    },
    While {
        condition: Expr,
        body: Block,
    },
    For {
        pattern: Pattern,
        iterable: Expr,
        body: Block,
    },
    Break,
    Continue,
    Provide {
        effect: String,
        provider: Expr,
        body: Block,
    },
    Scope(Block),
    Import(Import),
    Function(FunctionDecl),
    Type(TypeDecl),
    Class(ClassDecl),
    ValuePrototype {
        name: String,
        value: Expr,
        exported: bool,
    },
    TypePrototype {
        target: TypeExpr,
        methods: Vec<FunctionDecl>,
        exported: bool,
    },
    Effect(EffectDecl),
    State(StateDecl),
    Model(ModelDecl),
    /// View lowering turns this declaration into a function before checking.
    View(ViewDecl),
    /// A call with a child block. View lowering removes this node before checking.
    Widget {
        call: Expr,
        children: Block,
    },
    /// A view loop with `mut`, `at`, or `by`. View lowering removes this node before checking.
    ViewFor {
        item: String,
        index: Option<String>,
        iterable: Expr,
        mutable: bool,
        key: Option<Expr>,
        body: Block,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewDecl {
    pub function: FunctionDecl,
    pub cached: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Import {
    pub module: String,
    pub alias: Option<String>,
    pub names: Vec<String>,
    #[serde(default)]
    pub runtime_binding: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunctionDecl {
    pub name: String,
    pub parameters: Vec<Parameter>,
    pub body: Option<Block>,
    pub return_type: Option<TypeExpr>,
    pub uses: Vec<String>,
    pub fails: Vec<TypeExpr>,
    pub exported: bool,
    pub type_parameters: Vec<String>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeDecl {
    pub name: String,
    pub target: TypeExpr,
    pub exported: bool,
    pub type_parameters: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldDecl {
    pub name: String,
    pub annotation: TypeExpr,
    pub default: Option<Expr>,
    pub mutable: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassDecl {
    pub name: String,
    /// A struct declares its immutable fields through a bodyless constructor.
    #[serde(default)]
    pub is_struct: bool,
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<FunctionDecl>,
    pub constructor: Option<FunctionDecl>,
    pub destructor: Option<FunctionDecl>,
    pub exported: bool,
    pub type_parameters: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectDecl {
    pub name: String,
    pub operations: Vec<FunctionDecl>,
    pub exported: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatePattern {
    pub name: String,
    pub bindings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateTarget {
    pub name: String,
    pub arguments: Vec<Expr>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub source: StatePattern,
    pub event: String,
    pub parameters: Vec<Parameter>,
    pub target: StateTarget,
    pub guard: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateDecl {
    pub name: String,
    pub start: StateTarget,
    pub transitions: Vec<Transition>,
    pub exported: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelProperty {
    pub predicate: Expr,
    pub kind: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelDecl {
    pub name: String,
    pub state: String,
    pub properties: Vec<ModelProperty>,
    pub required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnotationTarget {
    Function,
    Class,
    Method,
    Field,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub name: String,
    pub arguments: Vec<Argument>,
    pub kind: AnnotationTarget,
    pub owner: Option<String>,
    pub target: String,
    pub span: Span,
    pub expansion: Option<Expansion>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Expansion {
    #[serde(default)]
    pub qualified_name: String,
    pub definition: Span,
    pub source: String,
    pub names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MacroDecl {
    pub name: String,
    pub exported: bool,
    pub parameters: Vec<Parameter>,
    pub target: AnnotationTarget,
    /// A metadata declaration has no template.
    pub template: Vec<TemplatePart>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TemplatePart {
    Text(String),
    Slot(String),
    Members {
        annotation: String,
        parameter: Option<String>,
    },
    Each {
        annotation: String,
        body: Vec<TemplatePart>,
    },
    MemberValue(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub module: Option<String>,
    /// Cleared by view lowering. Ordinary programs keep their original wire format.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_views: bool,
    pub statements: Vec<Stmt>,
    #[serde(default)]
    pub macros: Vec<MacroDecl>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    pub span: Span,
}
