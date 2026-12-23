import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { artifacts, summarize } from "./coverage-report.mjs";

const source = fileURLToPath(import.meta.url);
const packages = [{ id: "tool", name: "tool", sources: [source],
  targets: [{ name: "tool", src_path: source, kind: ["bin"] }] }];
const report = (lines, regions = lines) => ({
  type: "llvm.coverage.json.export",
  data: [{ files: [{ filename: source, summary: { lines, regions } }] }],
});

test("exact 95% passes; rounding to 95% does not pass", () => {
  assert.equal(summarize(report({ count: 100, covered: 95 }), packages).status, "passed");
  const result = summarize(report({ count: 10001, covered: 9500 }), packages);
  assert.equal(result.status, "failed");
  assert.match(result.failures.join("\n"), /below 95%/);
});

test("region coverage and each product crate must independently reach 95%", () => {
  const result = summarize(report({ count: 100, covered: 100 }, { count: 100, covered: 94 }), packages);
  assert.equal(result.overall.lines.percent, 100);
  assert.equal(result.status, "failed");
  assert.match(result.failures.join("\n"), /tool: regions/);
  const missing = { id: "missing", name: "missing", sources: [], targets: [] };
  assert.match(summarize(report({ count: 100, covered: 100 }), [...packages, missing]).failures.join("\n"),
    /missing: zero measurable/);
});

test("zero counts and absent region data cannot satisfy the coverage requirement", () => {
  assert.equal(summarize(report({ count: 0, covered: 0 }), packages).status, "failed");
  assert.throws(() => summarize(report({ count: 1, covered: 1 }, null), packages),
    /Missing or invalid regions/);
});

test("Cargo test binaries alone cannot stand in for the product CLI", () => {
  const item = {
    reason: "compiler-artifact", package_id: "tool", target: packages[0].targets[0],
    profile: { test: true }, executable: "test-tool", filenames: ["test-tool"],
  };
  assert.throws(() => artifacts([item], packages), /Missing product binary/);
  const product = { ...item, profile: { test: false }, executable: "tool", filenames: ["tool"] };
  assert.equal(artifacts([item, product], packages).length, 2);
  assert.throws(() => artifacts([product], packages), /no workspace test executables/);
});

test("real Rust archives retain uncalled modules; child CLIs and external example tools contribute coverage", {
  skip: process.env.PEAR_COVERAGE_INTEGRATION !== "1",
}, () => {
  const run = resolve(".groundwork/tmp/coverage-harness-tests", randomUUID());
  const fixture = join(run, "fixture");
  const write = (path, text) => {
    const full = join(fixture, path);
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, text);
  };
  const exercise = name => {
    const evidence = join(run, name);
    const child = spawnSync("timeout", ["--kill-after=5s", "60s", "node",
      fileURLToPath(new URL("./coverage-report.mjs", import.meta.url))], {
      cwd: fixture, encoding: "utf8",
      env: { ...process.env, GROUNDWORK_EVIDENCE_DIR: evidence },
    });
    writeFileSync(join(run, `${name}.log`), `${child.stdout || ""}${child.stderr || ""}`);
    assert.ifError(child.error);
    return { status: child.status, evidence };
  };
  try {
    write("Cargo.toml", '[workspace]\nmembers = ["logic", "cli"]\nresolver = "2"\n');
    write("logic/Cargo.toml", '[package]\nname = "logic"\nversion = "0.0.0"\nedition = "2021"\n');
    write("logic/src/lib.rs", "pub mod unused;\npub fn reached() -> i32 { 42 }\n");
    write("logic/src/unused.rs", "pub fn uncalled() -> i32 {\n    7\n}\n");
    write("cli/Cargo.toml", '[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n[dependencies]\nlogic = { path = "../logic" }\n[[example]]\nname = "report"\npath = "../tools/report.rs"\n');
    write("cli/src/main.rs", 'fn main() { println!("{}", logic::reached()); }\n');
    write("tools/report.rs", 'fn main() { println!("report tool"); }\n');
    write("cli/tests/cli.rs", `#[test]
fn cli() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_probe")).output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "42\\n");
    let tool = std::path::PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap())
        .join("debug/examples/report");
    let report = std::process::Command::new(tool).output().unwrap();
    assert!(report.status.success());
    assert_eq!(String::from_utf8(report.stdout).unwrap(), "report tool\\n");
}
`);
    const cold = exercise("uncalled");
    assert.equal(cold.status, 1, `Expected the uncalled-module coverage failure: ${cold.evidence}`);
    const coldSummary = JSON.parse(readFileSync(join(cold.evidence, "coverage-summary.json"), "utf8"));
    assert.equal(coldSummary.crates.find(crate => crate.name === "probe").lines.percent, 100);
    const exported = JSON.parse(readFileSync(join(cold.evidence, "coverage.json"), "utf8"));
    const unused = exported.data[0].files.find(file => file.filename.endsWith("/unused.rs"));
    assert.ok(unused?.summary.lines.count > 0, "The uncalled module must remain in the denominator.");
    assert.equal(unused.summary.lines.covered, 0);
    const example = exported.data[0].files.find(file => file.filename.endsWith("/tools/report.rs"));
    assert.ok(example?.summary.lines.count > 0, "The external example tool must be included.");
    assert.equal(example.summary.lines.percent, 100);
    const objectReport = JSON.parse(readFileSync(join(cold.evidence, "objects.json"), "utf8"));
    assert.ok(objectReport.objects.some(path => path.endsWith(".o")), "Product archive objects must be read.");

    write("logic/tests/cover.rs", "#[test]\nfn call() { assert_eq!(logic::unused::uncalled(), 7); }\n");
    const covered = exercise("covered");
    assert.equal(covered.status, 0, `Expected all product code covered: ${covered.evidence}`);
    const summary = JSON.parse(readFileSync(join(covered.evidence, "coverage-summary.json"), "utf8"));
    assert.equal(summary.overall.lines.percent, 100);
    assert.equal(summary.overall.regions.percent, 100);

    write("logic/tests/cover.rs", '#[test]\nfn call() { panic!("fixture test failure"); }\n');
    const failed = exercise("failed-test");
    assert.equal(failed.status, 1);
    assert.match(readFileSync(join(failed.evidence, "failure.txt"), "utf8"), /cargo test .*failed/);
    assert.equal(existsSync(join(failed.evidence, "coverage-summary.json")), false);
    console.log(`Coverage harness fixture evidence: ${run}`);
  } finally {
    rmSync(fixture, { recursive: true, force: true });
  }
});
