use super::{ir::*, symbol};
use crate::{Result, error};
use pear_core::{
    contracts::CheckedProgram,
    types::{ERROR_UNION_NAME, Type},
};
use std::collections::BTreeMap;

#[derive(Debug)]
pub(super) struct Descriptors {
    prefix: String,
    names: BTreeMap<Type, String>,
    pub definitions: BTreeMap<String, Descriptor>,
    pub helpers: BTreeMap<String, Code>,
}

#[derive(Debug, Default)]
pub(super) struct Descriptor {
    pub kind: i64,
    pub nominal: Option<String>,
    pub children: Vec<String>,
    pub fields: Vec<String>,
    pub predicate: Option<String>,
    pub destructor: Option<String>,
}

impl Descriptors {
    pub fn new(function: &str) -> Self {
        Self {
            prefix: format!("{}_boundary", symbol(function)),
            names: BTreeMap::new(),
            definitions: BTreeMap::new(),
            helpers: BTreeMap::new(),
        }
    }

    pub fn add(&mut self, checked: &CheckedProgram, ty: &Type) -> Result<String> {
        if let Some(name) = self.names.get(ty) {
            return Ok(name.clone());
        }
        let name = format!("{}_{}", self.prefix, self.names.len());
        self.names.insert(ty.clone(), name.clone());
        let mut children = Vec::new();
        let mut described_children = Vec::new();
        let mut fields = Vec::new();
        let mut nominal = None;
        let mut predicate = None;
        let mut destructor = None;
        let kind = match ty {
            Type::Unit => "PEAR_TYPE_UNIT",
            Type::Bool => "PEAR_TYPE_BOOL",
            Type::Int => "PEAR_TYPE_INT",
            Type::Nat => "PEAR_TYPE_NAT",
            Type::Float => "PEAR_TYPE_FLOAT",
            Type::String => "PEAR_TYPE_STRING",
            Type::Bytes => "PEAR_TYPE_BYTES",
            Type::Never => "PEAR_TYPE_UNION",
            Type::Tuple(items) => {
                children.extend(items.iter().cloned());
                "PEAR_TYPE_TUPLE"
            }
            Type::Result(ok, failure) => {
                children.extend([*ok.clone(), *failure.clone()]);
                "PEAR_TYPE_RESULT"
            }
            Type::Task(_) => "PEAR_TYPE_TASK",
            Type::Function(_) => "PEAR_TYPE_FUNCTION",
            Type::State {
                machine,
                stage: Some(stage),
            } => {
                let schema = format!("{machine}.{stage}");
                let payload = checked
                    .state_fields
                    .get(machine)
                    .and_then(|stages| stages.get(stage))
                    .ok_or_else(|| {
                        error(format!(
                            "effect boundary has no checked stage schema for {schema}"
                        ))
                    })?;
                let payload = self.add(checked, &Type::Tuple(payload.clone()))?;
                let stage_type = self.add(checked, &Type::String)?;
                let base = format!("{name}_state");
                self.definitions.insert(
                    base.clone(),
                    Descriptor {
                        kind: 11,
                        nominal: Some(machine.clone()),
                        children: vec![stage_type, payload],
                        fields: vec!["__stage".into(), "__payload".into()],
                        ..Default::default()
                    },
                );
                described_children.push(base);
                nominal = Some(schema);
                let check = format!("{name}_stage");
                self.helpers
                    .insert(check.clone(), predicate_check(stage, true)?);
                predicate = Some(check);
                "PEAR_TYPE_REFINEMENT"
            }
            Type::Named(class, arguments) if class == ERROR_UNION_NAME => {
                children.extend(arguments.iter().cloned());
                "PEAR_TYPE_UNION"
            }
            Type::Named(class, arguments) if ["List", "Map", "Set"].contains(&class.as_str()) => {
                children.extend(arguments.iter().cloned());
                match class.as_str() {
                    "List" => "PEAR_TYPE_LIST",
                    "Map" => "PEAR_TYPE_MAP",
                    _ => "PEAR_TYPE_SET",
                }
            }
            Type::Named(class, _) if class == "std.json.Value" => {
                nominal = Some(class.clone());
                children.extend([
                    Type::Unit,
                    Type::Bool,
                    Type::Int,
                    Type::Nat,
                    Type::Float,
                    Type::String,
                    Type::Named("List".into(), vec![ty.clone()]),
                    Type::Named("Map".into(), vec![Type::String, ty.clone()]),
                ]);
                "PEAR_TYPE_UNION"
            }
            Type::Named(class, _) if class == "std.json.Cursor" => "PEAR_TYPE_JSON_CURSOR",
            Type::Named(class, _)
                if [
                    "std.secret.Secret",
                    "std.regex.Regex",
                    "std.data.PackedInts",
                    "std.data.PackedNats",
                    "std.stream.StdoutWriter",
                    "std.json.Document",
                    "std.json.Parser",
                    "std.concurrency.Pool",
                    "std.ui.Ui",
                ]
                .contains(&class.as_str()) =>
            {
                nominal = Some(class.clone());
                "PEAR_TYPE_RESOURCE"
            }
            Type::Named(class, _) if checked.refinements.contains_key(class) => {
                nominal = Some(class.clone());
                children.push(checked.refinements[class].base.clone());
                let check = format!("{name}_predicate");
                self.helpers.insert(
                    check.clone(),
                    predicate_check(&format!("{class}.check"), false)?,
                );
                predicate = Some(check);
                "PEAR_TYPE_REFINEMENT"
            }
            Type::Named(class, arguments) => {
                nominal = Some(class.clone());
                let parameters = checked
                    .functions
                    .get(class)
                    .map(|signature| &signature.type_parameters);
                let substitutions: BTreeMap<_, _> = parameters
                    .into_iter()
                    .flatten()
                    .cloned()
                    .zip(arguments.iter().cloned())
                    .collect();
                let schema = checked.fields.get(class).ok_or_else(|| {
                    error(format!(
                        "effect boundary has no checked field schema for {class}"
                    ))
                })?;
                for (field, ty) in schema {
                    fields.push(field.clone());
                    children.push(substitute(ty, &substitutions));
                }
                let drop = format!("{class}.destruct");
                if checked.functions.contains_key(&drop) {
                    let callback = format!("{name}_destruct");
                    self.helpers.insert(callback.clone(), drop_callback(&drop)?);
                    destructor = Some(callback);
                }
                "PEAR_TYPE_OBJECT"
            }
            Type::Unknown | Type::Variable(_) | Type::State { stage: None, .. } => {
                return Err(error(format!(
                    "effect boundary requires a concrete serializable checked type, found {ty}"
                )));
            }
        };
        described_children.extend(
            children
                .iter()
                .map(|ty| self.add(checked, ty))
                .collect::<Result<Vec<_>>>()?,
        );
        let children = described_children;
        let kind = [
            "UNIT",
            "BOOL",
            "INT",
            "NAT",
            "FLOAT",
            "STRING",
            "BYTES",
            "TUPLE",
            "LIST",
            "MAP",
            "SET",
            "OBJECT",
            "RESULT",
            "TASK",
            "RESOURCE",
            "FUNCTION",
            "UNION",
            "REFINEMENT",
            "JSON_CURSOR",
        ]
        .iter()
        .position(|tag| kind.strip_prefix("PEAR_TYPE_") == Some(*tag))
        .ok_or_else(|| error("unknown boundary kind"))? as i64;
        self.definitions.insert(
            name.clone(),
            Descriptor {
                kind,
                nominal,
                children,
                fields,
                predicate,
                destructor,
            },
        );
        Ok(name)
    }
}

pub(super) fn drop_callback(name: &str) -> Result<Code> {
    let mut g = Graph::new(vec![Ty::Ptr, Ty::Ptr], Ty::Void, Default::default());
    let array = g.array(&[Arg::Param(1)]);
    let value = g.ptr(
        "pear_call",
        vec![CTX, Arg::Str(name.into()), Arg::Size(1), array],
    );
    g.void("pear_drop", vec![CTX, value]);
    g.end(Terminator::Return(Arg::Null));
    g.finish()
}

fn predicate_check(name: &str, stage: bool) -> Result<Code> {
    use Arg::*;
    let mut g = Graph::new(
        vec![Ty::Ptr, Ty::Size, Ty::Ptr],
        Ty::Ptr,
        Default::default(),
    );
    let ok = g.saved(Int(0));
    if stage {
        let valid = g.binary(Bin::Eq, Param(1), Size(1));
        g.branch(valid, false, EXIT);
        let v = g.load(Ty::Ptr, Param(2), Size(0));
        let field = g.ptr("pear_field", vec![CTX, v, Str("__stage".into())]);
        let value = g.int(
            "pear_is_text",
            vec![field, Str(name.into()), Size(name.len())],
        );
        g.set(ok, value);
    } else {
        let result = g.ptr("pear_call", vec![CTX, Str(name.into()), Param(1), Param(2)]);
        let tag = g.int("pear_tag", vec![result.clone()]);
        let valid = g.binary(Bin::Eq, tag, Int(12));
        let release = g.block();
        g.branch(valid, false, release);
        let value = g.int("pear_result_is_ok", vec![CTX, result.clone()]);
        g.set(ok, value);
        g.join(release);
        g.void("pear_drop", vec![CTX, result]);
    }
    g.join(EXIT);
    let result = g.ptr("pear_bool", vec![Slot(ok)]);
    g.end(Terminator::Return(result));
    g.finish()
}

fn substitute(ty: &Type, bindings: &BTreeMap<String, Type>) -> Type {
    match ty {
        Type::Variable(name) => bindings.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Named(name, arguments) => Type::Named(
            name.clone(),
            arguments
                .iter()
                .map(|ty| substitute(ty, bindings))
                .collect(),
        ),
        Type::Tuple(items) => {
            Type::Tuple(items.iter().map(|ty| substitute(ty, bindings)).collect())
        }
        Type::Result(ok, failure) => Type::Result(
            Box::new(substitute(ok, bindings)),
            Box::new(substitute(failure, bindings)),
        ),
        Type::Task(value) => Type::Task(Box::new(substitute(value, bindings))),
        _ => ty.clone(),
    }
}
