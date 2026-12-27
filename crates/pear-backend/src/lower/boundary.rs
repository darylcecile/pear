use super::{quoted, symbol};
use crate::{Result, error};
use pear_core::{
    contracts::CheckedProgram,
    types::{ERROR_UNION_NAME, Type},
};
use std::{collections::BTreeMap, fmt::Write};

pub(super) struct Descriptors {
    prefix: String,
    names: BTreeMap<Type, String>,
    declarations: String,
    definitions: String,
}

impl Descriptors {
    pub fn new(function: &str) -> Self {
        Self {
            prefix: format!("{}_boundary", symbol(function)),
            names: BTreeMap::new(),
            declarations: String::new(),
            definitions: String::new(),
        }
    }

    pub fn source(&self) -> String {
        format!("{}{}", self.declarations, self.definitions)
    }

    pub fn add(&mut self, checked: &CheckedProgram, ty: &Type) -> Result<String> {
        if let Some(name) = self.names.get(ty) {
            return Ok(format!("&{name}"));
        }
        let name = format!("{}_{}", self.prefix, self.names.len());
        self.names.insert(ty.clone(), name.clone());
        writeln!(self.declarations, "static const PearType {name};").unwrap();
        let mut children = Vec::new();
        let mut described_children = Vec::new();
        let mut fields = Vec::new();
        let mut nominal = "NULL".to_owned();
        let mut predicate = "NULL".to_owned();
        let mut destructor = "NULL".to_owned();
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
                writeln!(
                    self.definitions,
                    "static const PearType *const {base}_children[]={{ {stage_type},{payload} }};\
                     static const char *const {base}_fields[]={{\"__stage\",\"__payload\"}};\
                     static const PearType {base}={{.kind=PEAR_TYPE_OBJECT,.name={},.count=2,\
                     .children={base}_children,.field_names={base}_fields}};",
                    quoted(machine)
                )
                .unwrap();
                described_children.push(format!("&{base}"));
                nominal = quoted(&schema);
                predicate = format!("{name}_stage");
                writeln!(self.definitions,
                    "static PearValue *{predicate}(PearContext *ctx,size_t argc,PearValue *const *argv){{\
                     PearValue *expected=pear_string({},{});\
                     int ok=argc==1&&pear_equal(pear_field(ctx,argv[0],\"__stage\"),expected);\
                     pear_drop(ctx,expected);return pear_bool(ok);}}", quoted(stage), stage.len()).unwrap();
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
                nominal = quoted(class);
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
                nominal = quoted(class);
                "PEAR_TYPE_RESOURCE"
            }
            Type::Named(class, _) if checked.refinements.contains_key(class) => {
                nominal = quoted(class);
                children.push(checked.refinements[class].base.clone());
                predicate = format!("{name}_predicate");
                writeln!(self.definitions,
                    "static PearValue *{predicate}(PearContext *ctx,size_t argc,PearValue *const *argv){{\
                     PearValue *r=pear_call(ctx,{},argc,argv);\
                     int ok=!pear_context_failed(ctx)&&pear_tag(r)==PEAR_RESULT&&pear_result_is_ok(ctx,r);\
                     pear_drop(ctx,r);return pear_bool(ok);}}",
                    quoted(&format!("{class}.check"))).unwrap();
                "PEAR_TYPE_REFINEMENT"
            }
            Type::Named(class, arguments) => {
                nominal = quoted(class);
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
                    destructor = format!("{name}_destruct");
                    writeln!(
                        self.definitions,
                        "static void {destructor}(PearContext *ctx,PearValue *self){{\
                         PearValue *r=pear_call(ctx,{},1,&self);pear_drop(ctx,r);}}",
                        quoted(&drop)
                    )
                    .unwrap();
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
        let count = children.len();
        let child_array = if children.is_empty() {
            "NULL".into()
        } else {
            writeln!(
                self.definitions,
                "static const PearType *const {name}_children[]={{ {} }};",
                children.join(",")
            )
            .unwrap();
            format!("{name}_children")
        };
        let field_array = if fields.is_empty() {
            "NULL".into()
        } else {
            writeln!(
                self.definitions,
                "static const char *const {name}_fields[]={{ {} }};",
                fields
                    .iter()
                    .map(|field| quoted(field))
                    .collect::<Vec<_>>()
                    .join(",")
            )
            .unwrap();
            format!("{name}_fields")
        };
        writeln!(
            self.definitions,
            "static const PearType {name}={{.kind={kind},.name={nominal},.count={count},\
             .children={child_array},.field_names={field_array},.refinement_check={predicate},\
             .destructor={destructor}}};"
        )
        .unwrap();
        Ok(format!("&{name}"))
    }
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
