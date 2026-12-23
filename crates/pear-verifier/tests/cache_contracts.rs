mod common;
use common::quiz;
use pear_verifier::IncrementalCache;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

fn erase_contract_carriers(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("call_contracts");
            fields.values_mut().for_each(erase_contract_carriers);
        }
        Value::Array(values) => values.iter_mut().for_each(erase_contract_carriers),
        _ => {}
    }
}

#[test]
fn pre_carrier_snapshots_cannot_authorize_body_reuse() {
    let directory = PathBuf::from(format!(
        "target/verifier-legacy-contracts-{}",
        std::process::id()
    ));
    let mut program = quiz(80);
    program
        .functions
        .get_mut("__main__.passed")
        .unwrap()
        .call_contracts
        .insert("bounded-intrinsic-origin".into());
    let mut cache = IncrementalCache::new(directory.clone());
    cache.update(&program).unwrap();
    let path = directory.join("queries.json");
    let mut envelope: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut snapshot: Value = serde_json::from_str(envelope["payload"].as_str().unwrap()).unwrap();
    erase_contract_carriers(&mut snapshot);
    let payload = serde_json::to_string(&snapshot).unwrap();
    envelope["version"] = 2.into();
    envelope["checksum"] = format!("{:x}", Sha256::digest(payload.as_bytes())).into();
    envelope["payload"] = payload.into();
    fs::write(path, serde_json::to_vec(&envelope).unwrap()).unwrap();
    let errors = cache.prepare(&program.entry, &program.modules).unwrap_err();
    assert_eq!(errors[0].code, "P501");
    assert!(errors[0].message.contains("unsupported version"));
    fs::remove_dir_all(directory).unwrap();
}
