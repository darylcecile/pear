use crate::ast::{Expr, Ownership};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt};

/// Not spellable as a source identifier; a user class named Union stays nominal.
pub const ERROR_UNION_NAME: &str = "$error-union";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Type {
    Unit,
    Bool,
    Int,
    Nat,
    Float,
    String,
    Bytes,
    Never,
    Unknown,
    /// Resolved nominal/error names are canonical module-qualified identifiers.
    /// Builtin constructors (List, Map, Set, Option) are unqualified.
    /// ERROR_UNION_NAME identifies unique error members sorted by Type::Ord.
    Named(String, Vec<Type>),
    Tuple(Vec<Type>),
    Result(Box<Type>, Box<Type>),
    Task(Box<Type>),
    Function(Box<FunctionType>),
    Variable(String),
    State {
        machine: String,
        stage: Option<String>,
    },
}

impl Type {
    /// Normalize primitive spellings; callers resolve other names before checking.
    pub fn named(name: &str) -> Self {
        match name {
            "Unit" => Self::Unit,
            "Bool" => Self::Bool,
            "Int" => Self::Int,
            "Nat" => Self::Nat,
            "Float" => Self::Float,
            "String" | "Text" => Self::String,
            "Bytes" => Self::Bytes,
            "Never" => Self::Never,
            _ => Self::Named(name.into(), vec![]),
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Self::Int | Self::Nat | Self::Float)
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(name, arguments) => write_arguments(
                f,
                if name == ERROR_UNION_NAME {
                    "Union"
                } else {
                    name
                },
                arguments,
            ),
            Self::Tuple(items) => write_arguments(f, "Tuple", items),
            Self::Result(ok, error) => write!(f, "Result[{ok}, {error}]"),
            Self::Task(result) => write!(f, "Task[{result}]"),
            Self::Function(signature) => {
                f.write_str("fn(")?;
                for (index, parameter) in signature.parameters.iter().enumerate() {
                    if index > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{}{}", parameter.mode.parameter_prefix(), parameter.ty)?;
                }
                write!(f, ") -> {}", signature.returns)?;
                if !signature.uses.is_empty() {
                    write!(
                        f,
                        " uses {}",
                        signature
                            .uses
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    )?;
                }
                if !signature.fails.is_empty() {
                    write!(
                        f,
                        " fails {}",
                        signature
                            .fails
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )?;
                }
                Ok(())
            }
            Self::Variable(name) => f.write_str(name),
            Self::State { machine, stage } => match stage {
                Some(stage) => write!(f, "{machine}.{stage}"),
                None => f.write_str(machine),
            },
            Self::Unknown => f.write_str("<unknown>"),
            primitive => write!(f, "{primitive:?}"),
        }
    }
}

fn write_arguments(f: &mut fmt::Formatter<'_>, name: &str, arguments: &[Type]) -> fmt::Result {
    f.write_str(name)?;
    if !arguments.is_empty() {
        f.write_str("[")?;
        for (index, argument) in arguments.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{argument}")?;
        }
        f.write_str("]")?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ParameterType {
    pub name: String,
    pub ty: Type,
    pub mode: Ownership,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FunctionType {
    pub parameters: Vec<ParameterType>,
    pub returns: Type,
    pub uses: BTreeSet<String>,
    pub fails: Vec<Type>,
    pub type_parameters: Vec<String>,
    /// Primitive lifecycle identities and inferred generic requirements, retained
    /// when this callable travels through source wrappers, aliases, or fields.
    #[serde(default)]
    pub call_contracts: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Refinement {
    pub name: String,
    pub base: Type,
    pub predicate: Expr,
    pub lower: Option<i64>,
    pub upper: Option<i64>,
}

impl Refinement {
    /// A finite candidate domain, not a proof that each value meets the predicate.
    pub fn finite_values(&self, limit: usize) -> Option<std::ops::RangeInclusive<i64>> {
        if !matches!(self.base, Type::Int | Type::Nat) {
            return None;
        }
        let (mut lower, upper) = (self.lower?, self.upper?);
        if self.base == Type::Nat {
            lower = lower.max(0);
        }
        let count = (i128::from(upper) - i128::from(lower) + 1).max(0);
        if count > limit as i128 {
            return None;
        }
        Some(lower..=upper)
    }
}
