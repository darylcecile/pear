use pear_core::{ast::*, contracts::CheckedProgram};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(crate) fn fingerprint(value: &impl Serialize) -> String {
    fn normalize(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.remove("id");
                fields.remove("span");
                for child in fields.values_mut() {
                    normalize(child);
                }
            }
            Value::Array(values) => values.iter_mut().for_each(normalize),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(value).expect("compiler syntax is serializable");
    normalize(&mut value);
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}

pub(crate) struct Declarations<'a> {
    pub functions: BTreeMap<String, &'a FunctionDecl>,
    pub states: BTreeMap<String, &'a StateDecl>,
    pub models: BTreeMap<String, &'a ModelDecl>,
    pub imports: BTreeMap<String, BTreeMap<String, String>>,
    canonical_functions: BTreeMap<String, String>,
}

impl<'a> Declarations<'a> {
    pub fn new(program: &'a CheckedProgram) -> Self {
        let mut result = Self {
            functions: BTreeMap::new(),
            states: BTreeMap::new(),
            models: BTreeMap::new(),
            imports: BTreeMap::new(),
            canonical_functions: BTreeMap::new(),
        };
        for (fallback, unit) in std::iter::once(("__main__", &program.entry)).chain(
            program
                .modules
                .iter()
                .map(|(name, unit)| (name.as_str(), unit)),
        ) {
            let module = unit.program.module.as_deref().unwrap_or(fallback);
            let imports = result.imports.entry(module.into()).or_default();
            for statement in &unit.program.statements {
                match &statement.kind {
                    StmtKind::Import(import) => {
                        if import.names.is_empty() {
                            let root = import.module.split('.').next().unwrap_or("");
                            imports.insert(
                                import.alias.clone().unwrap_or_else(|| root.into()),
                                if import.alias.is_some() {
                                    import.module.clone()
                                } else {
                                    root.into()
                                },
                            );
                        } else {
                            for name in &import.names {
                                imports.insert(name.clone(), format!("{}.{}", import.module, name));
                            }
                        }
                    }
                    StmtKind::Function(function) => {
                        result
                            .functions
                            .insert(format!("{module}.{}", function.name), function);
                    }
                    StmtKind::State(state) => {
                        result
                            .states
                            .insert(format!("{module}.{}", state.name), state);
                    }
                    StmtKind::Model(model) => {
                        result
                            .models
                            .insert(format!("{module}.{}", model.name), model);
                    }
                    StmtKind::Class(class) if class.is_struct => {
                        // Callers depend on the type name, not a `construct` member.
                        if let Some(constructor) = &class.constructor {
                            result
                                .functions
                                .insert(format!("{module}.{}", class.name), constructor);
                        }
                    }
                    StmtKind::Class(class) => {
                        for function in class
                            .methods
                            .iter()
                            .chain(&class.constructor)
                            .chain(&class.destructor)
                        {
                            result.functions.insert(
                                format!("{module}.{}.{}", class.name, function.name),
                                function,
                            );
                        }
                    }
                    StmtKind::TypePrototype {
                        target, methods, ..
                    } => {
                        for function in methods {
                            let name = format!("{module}.{}.{}", target.name, function.name);
                            if let Some(target) = program.symbols.get(&statement.id) {
                                result
                                    .canonical_functions
                                    .insert(name.clone(), format!("{target}.{}", function.name));
                            }
                            result.functions.insert(name, function);
                        }
                    }
                    _ => {}
                }
            }
        }
        result
    }

    pub fn function_name<'b>(&'b self, name: &'b str) -> &'b str {
        self.canonical_functions
            .get(name)
            .map_or(name, String::as_str)
    }

    pub fn has_function(&self, name: &str) -> bool {
        self.functions.contains_key(name)
            || self
                .canonical_functions
                .values()
                .any(|canonical| canonical == name)
    }

    pub fn resolve(&self, module: &str, name: &str) -> String {
        let (head, tail) = name.split_once('.').unwrap_or((name, ""));
        if let Some(import) = self.imports.get(module).and_then(|items| items.get(head)) {
            if tail.is_empty() {
                import.clone()
            } else {
                format!("{import}.{tail}")
            }
        } else if name.starts_with(&format!("{module}."))
            || self.has_function(name)
            || self.states.contains_key(name)
        {
            name.into()
        } else {
            format!("{module}.{name}")
        }
    }

    pub fn module_of(&self, canonical: &str) -> &str {
        let canonical = self
            .canonical_functions
            .iter()
            .find_map(|(name, resolved)| (resolved == canonical).then_some(name.as_str()))
            .unwrap_or(canonical);
        self.imports
            .keys()
            .filter(|module| {
                canonical
                    .strip_prefix(module.as_str())
                    .is_some_and(|suffix| suffix.starts_with('.'))
            })
            .max_by_key(|module| module.len())
            .map(String::as_str)
            .unwrap_or("__main__")
    }
}

pub(crate) fn expression_name(expression: &Expr) -> Option<String> {
    match &expression.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Member { value, name } => Some(format!("{}.{}", expression_name(value)?, name)),
        _ => None,
    }
}
