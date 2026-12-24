mod support;

use support::{Fixture, cli, json};

#[test]
fn expansion_keeps_the_original_and_rechecks_generated_bodies_after_edits() {
    let project = Fixture::new();
    let main = project.write(
        "main.pr",
        r#"import tags.{get}
@get("/health")
fn health() -> String { "ok" }
log(health())
log(route_health())
"#,
    );
    let template = r#"module tags
export macro get(path: String) on function {
  fn route_$target() -> String { $path + ": " + $target() }
}
"#;
    project.write("tags.pr", template);
    let invoke = |command: &str| {
        let result = cli(&[
            command,
            main.to_str().unwrap(),
            "--json",
            "--cache-dir",
            project.0.to_str().unwrap(),
        ]);
        let report = json(&result);
        assert!(result.status.success(), "{report}");
        report
    };
    let report = invoke("expand");
    let site = &report["expansions"][0];
    assert_eq!(site["names"][0], "route_health");
    assert_eq!(site["range"], serde_json::json!([2, 1, 2, 16]));
    assert!(
        site["source"]
            .as_str()
            .unwrap()
            .contains("\"/health\" + \": \" + health()")
    );
    assert!(report["execution"].is_null());
    assert_eq!(invoke("lint")["diagnostics"], serde_json::json!([]));
    assert_eq!(invoke("run")["stdout"], "ok\n/health: ok\n");
    project.write("tags.pr", &template.replace("\": \"", "\" = \""));
    let edited = invoke("run");
    assert_eq!(edited["stdout"], "ok\n/health = ok\n");
    assert!(
        edited["reused"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key == "body:__main__.health")
    );
}

#[test]
fn class_macros_read_typed_member_metadata_and_add_checked_methods() {
    let project = Fixture::new();
    let output = cli(&[
        "run",
        "examples/macros/main.pr",
        "--json",
        "--cache-dir",
        project.0.to_str().unwrap(),
    ]);
    let report = json(&output);
    assert!(output.status.success(), "{report}");
    assert_eq!(report["stdout"], "--verbose\nport\nverbose=false\n10\n");
}

#[test]
fn controllers_dispatch_only_their_own_marked_methods_on_the_selected_instance() {
    let project = Fixture::new();
    project.write("router.pr", include_str!("../../../examples/web/router.pr"));
    let main = project.write(
        "main.pr",
        r#"
import router as http
import std.net as net

@http.controller("/api")
class Status {
  construct(message: String) {}
  @http.get("/ready") fn ready() -> String { self.message + "\n" }
  fn hidden() -> String { "private" }
}

@http.controller
class Home {
  @http.get("/") fn home() -> String { "hello" }
}

let app = Status("ready")
log(app.dispatch("/api/ready").ends_with("ready\n"))
log(app.dispatch("/ready").starts_with("HTTP/1.1 404"))
log(Home().dispatch("/").ends_with("hello"))
"#,
    );
    let path = main.to_str().unwrap();
    let expand = cli(&["expand", path, "--json", "--no-cache"]);
    let report = json(&expand);
    assert!(expand.status.success(), "{report}");
    let controller = &report["expansions"][0];
    assert_eq!(controller["definition"]["name"], "router.controller");
    let source = controller["source"].as_str().unwrap();
    assert!(source.contains("self.ready()") && !source.contains("self.hidden()"));
    let run = cli(&["run", path, "--no-cache"]);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"true\ntrue\ntrue\n");
}
