import {
  closeSync, existsSync, mkdirSync, openSync, readFileSync, readdirSync,
  realpathSync, rmSync, statSync, utimesSync, writeFileSync,
} from "node:fs";
import { randomUUID } from "node:crypto";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const minimum = 95;
const productKinds = new Set(["lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro", "bin", "example", "custom-build"]);
const metricNames = ["lines", "regions"];

function requireThat(condition, message) {
  if (!condition) throw new Error(message);
}

function inside(path, directory) {
  const child = relative(directory, path);
  return child === "" || (!child.startsWith(`..${sep}`) && child !== ".." && !isAbsolute(child));
}

function rustFiles(directory) {
  if (!existsSync(directory)) return [];
  return readdirSync(directory, { withFileTypes: true }).flatMap(entry => {
    if (["target", ".git", ".groundwork"].includes(entry.name)) return [];
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return rustFiles(path);
    return entry.isFile() && entry.name.endsWith(".rs") ? [realpathSync(path)] : [];
  });
}

export function inventory(metadata) {
  const members = new Set(metadata.workspace_members);
  const packages = metadata.packages.filter(pkg => members.has(pkg.id)).map(pkg => {
    const directory = dirname(pkg.manifest_path);
    const targets = pkg.targets.filter(target => target.kind.some(kind => productKinds.has(kind)));
    // Test-only directories are not product source. Explicit product targets there still count.
    const externalSources = targets.filter(target => !inside(target.src_path, directory))
      .flatMap(target => rustFiles(dirname(target.src_path)));
    const sources = [...new Set([...rustFiles(directory), ...externalSources])].filter(path => {
      const top = relative(directory, path).split(sep)[0];
      return !["tests", "benches", "examples"].includes(top) || targets.some(target =>
        realpathSync(target.src_path) === path ||
        (dirname(target.src_path) !== directory && inside(path, dirname(target.src_path))));
    });
    return { id: pkg.id, name: pkg.name, directory, targets, sources };
  }).filter(pkg => pkg.targets.length);
  requireThat(packages.length > 0, "Cargo metadata contains no workspace product crates.");
  // A nested workspace package owns its own files, not those of its parent package.
  for (const pkg of packages) {
    pkg.sources = pkg.sources.filter(path => !packages.some(other =>
      other !== pkg && !inside(pkg.directory, other.directory) && inside(path, other.directory)));
    requireThat(pkg.sources.length > 0, `No product Rust source found for ${pkg.name}.`);
  }
  return packages;
}

export function artifacts(messages, packages) {
  const members = new Set(packages.map(pkg => pkg.id));
  const result = messages.filter(item => item.reason === "compiler-artifact" && members.has(item.package_id));
  const tests = result.filter(item => item.profile.test && item.executable);
  requireThat(tests.length > 0, "Cargo produced no workspace test executables.");
  for (const pkg of packages) {
    for (const target of pkg.targets) {
      requireThat(result.some(item =>
        item.package_id === pkg.id && item.target.src_path === target.src_path &&
        item.target.name === target.name && !item.profile.test &&
        (item.executable || item.filenames.some(path => /\.(rlib|a|so|dylib|dll)$/.test(path)))),
      `Missing product binary or library: ${pkg.name}/${target.name}.`);
    }
  }
  return result;
}

export function summarize(report, packages) {
  requireThat(report.type === "llvm.coverage.json.export" && report.data?.length === 1,
    "Expected one LLVM coverage export.");
  const sourceFiles = new Set(packages.flatMap(pkg => pkg.sources));
  const files = report.data[0].files;
  requireThat(Array.isArray(files) && files.length > 0, "LLVM exported no product source coverage.");
  const mapped = new Map();
  for (const file of files) {
    const path = realpathSync(file.filename);
    requireThat(sourceFiles.has(path), `Unexpected non-product source in report: ${path}`);
    requireThat(!mapped.has(path), `Duplicate source in coverage report: ${path}`);
    mapped.set(path, file.summary);
  }
  const total = summaries => Object.fromEntries(metricNames.map(metric => {
    let count = 0;
    let covered = 0;
    for (const summary of summaries) {
      const value = summary[metric];
      requireThat(value && Number.isSafeInteger(value.count) && Number.isSafeInteger(value.covered) &&
        value.count >= 0 && value.covered >= 0 && value.covered <= value.count,
      `Missing or invalid ${metric} coverage counts.`);
      count += value.count;
      covered += value.covered;
    }
    return [metric, { count, covered, percent: count ? covered * 100 / count : 0 }];
  }));
  const crates = packages.map(pkg => ({
    name: pkg.name,
    ...total(pkg.sources.filter(path => mapped.has(path)).map(path => mapped.get(path))),
    mappedFiles: pkg.sources.filter(path => mapped.has(path)),
    unmappedFiles: pkg.sources.filter(path => !mapped.has(path)),
  }));
  const overall = total([...mapped.values()]);
  const failures = [];
  for (const item of [{ name: "workspace", ...overall }, ...crates]) {
    for (const metric of metricNames) {
      const value = item[metric];
      if (value.count === 0) failures.push(`${item.name}: zero measurable ${metric}.`);
      else if (value.covered * 100 < minimum * value.count)
        failures.push(`${item.name}: ${metric} ${value.percent.toFixed(4)}% is below ${minimum}%.`);
    }
  }
  return { minimum, status: failures.length ? "failed" : "passed", overall, crates, failures };
}

function main() {
  const root = realpathSync(process.cwd());
  const id = randomUUID();
  const work = resolve(".groundwork/tmp/coverage-work", id);
  const evidence = resolve(process.env.GROUNDWORK_EVIDENCE_DIR ||
    process.env.VERIFY_ARTIFACTS || `.groundwork/tmp/coverage-evidence/${id}`);
  mkdirSync(evidence, { recursive: true });
  mkdirSync(join(work, "profiles"), { recursive: true });
  mkdirSync(join(work, "objects"), { recursive: true });
  mkdirSync(join(work, "scratch"), { recursive: true });
  console.log(`Coverage evidence: ${evidence}`);
  const save = (name, value) => writeFileSync(join(evidence, name), value);
  const json = (name, value) => save(name, `${JSON.stringify(value, null, 2)}\n`);
  const commands = [];
  let environment = { ...process.env, TMPDIR: join(work, "scratch") };
  function run(command, args, output, { binary = false, env = environment } = {}) {
    commands.push({ command, args, stdout: output ?? null });
    json("commands.json", commands);
    const out = output ? openSync(join(evidence, output), "w") : undefined;
    const err = openSync(join(evidence, "commands.stderr.log"), "a");
    let result;
    try {
      result = spawnSync(command, args, {
        cwd: root, env, encoding: binary ? null : "utf8",
        stdio: ["ignore", out ?? "pipe", err],
        // Must hold one instrumented object file from `ar p`.
        maxBuffer: 512 * 1024 * 1024,
      });
    } finally {
      if (out !== undefined) closeSync(out);
      closeSync(err);
    }
    requireThat(!result.error && result.status === 0,
      `${command} ${args.join(" ")} failed (${result.error?.message || result.signal || result.status}). See commands.stderr.log${output ? ` and ${output}` : ""}.`);
    return result.stdout;
  }
  try {
    requireThat(existsSync(join(root, "Cargo.toml")), "Cargo.toml is missing.");
    const rustc = run("rustc", ["--version", "--verbose"]);
    const host = /^host: (.+)$/m.exec(rustc)?.[1];
    const llvmMajor = /^LLVM version: (\d+)\./m.exec(rustc)?.[1];
    requireThat(host && llvmMajor, "Cannot identify rustc's host and LLVM version.");
    const sysroot = run("rustc", ["--print", "sysroot"]).trim();
    const tool = (variable, name) => {
      const bundled = join(sysroot, "lib", "rustlib", host, "bin", name);
      return process.env[variable] || (existsSync(bundled) ? bundled : name);
    };
    const cov = tool("LLVM_COV", "llvm-cov");
    const profdata = tool("LLVM_PROFDATA", "llvm-profdata");
    const covVersion = run(cov, ["--version"]);
    const profdataVersion = run(profdata, ["--version"]);
    save("tooling.txt", `${rustc}\n${cov}: ${covVersion}\n${profdata}: ${profdataVersion}\n${run("cargo", ["--version"])}`);
    for (const [name, version] of [[cov, covVersion], [profdata, profdataVersion]]) {
      requireThat(/\bversion\s+(\d+)\./i.exec(version)?.[1] === llvmMajor,
        `${name} must match rustc LLVM ${llvmMajor}. Set LLVM_COV and LLVM_PROFDATA or install this Rust toolchain's llvm-tools-preview component.`);
    }
    // Explicit encoded flags take precedence over caller/config flags that could disable coverage.
    const flags = ["-C", "instrument-coverage", "-C", "link-dead-code", "-C", "opt-level=0",
      "-C", "codegen-units=1", "-C", "debuginfo=2"];
    environment = {
      ...environment,
      CARGO_TARGET_DIR: join(work, "target"),
      CARGO_BUILD_BUILD_DIR: join(work, "target"),
      CARGO_INCREMENTAL: "0",
      CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f"),
      CARGO_ENCODED_RUSTDOCFLAGS: flags.join("\x1f"),
      LLVM_PROFILE_FILE: join(work, "profiles", "%p-%m.profraw"),
    };
    save("instrumentation.txt", `${flags.join(" ")}\nLLVM_PROFILE_FILE=${environment.LLVM_PROFILE_FILE}\nCARGO_TARGET_DIR=${environment.CARGO_TARGET_DIR}\n`);
    run("cargo", ["metadata", "--format-version=1", "--no-deps", "--all-features"], "metadata.json");
    const packages = inventory(JSON.parse(readFileSync(join(evidence, "metadata.json"), "utf8")));
    json("source-inventory.json", packages);
    const cargoArgs = ["--workspace", "--all-targets", "--all-features", "--message-format=json"];
    run("cargo", ["build", ...cargoArgs], "cargo-build.jsonl");
    const beforeTests = new Set(readdirSync(join(work, "profiles")));
    run("cargo", ["test", ...cargoArgs, "--no-fail-fast"], "cargo-test.jsonl");
    requireThat(readdirSync(join(work, "profiles")).some(path => !beforeTests.has(path) && path.endsWith(".profraw")),
      "Workspace tests produced no fresh raw coverage profiles.");
    run("cargo", ["test", "--workspace", "--all-features", "--doc"], "cargo-doctest.log");
    const messages = ["cargo-build.jsonl", "cargo-test.jsonl"].flatMap(name =>
      readFileSync(join(evidence, name), "utf8").split("\n")
        .filter(line => line.startsWith("{")).map(line => JSON.parse(line)));
    const built = artifacts(messages, packages);
    const objects = new Set();
    const archives = new Set();
    for (const item of built) {
      if (item.executable) objects.add(item.executable);
      if (item.target.kind.some(kind => productKinds.has(kind))) {
        for (const path of item.filenames) {
          if (/\.(rlib|a)$/.test(path)) archives.add(path);
          else if (/\.(so|dylib|dll)$/.test(path)) objects.add(path);
        }
      }
    }
    for (const archive of archives) {
      requireThat(existsSync(archive), `Missing product archive: ${archive}`);
      const members = run("ar", ["t", archive]).trim().split("\n").filter(name => name.endsWith(".o"));
      requireThat(members.length > 0, `No object code in product archive: ${archive}`);
      for (const member of members) {
        const bytes = run("ar", ["p", archive, member], undefined, { binary: true });
        if (!bytes.includes(Buffer.from("__llvm_covmap")) && !bytes.includes(Buffer.from(".lcovmap"))) continue;
        const path = join(work, "objects", `${objects.size}.o`);
        writeFileSync(path, bytes);
        const timestamp = statSync(archive).mtime;
        utimesSync(path, timestamp, timestamp);
        objects.add(path);
      }
    }
    requireThat(objects.size > 0, "No instrumented workspace objects found.");
    for (const object of objects) {
      requireThat(existsSync(object) && statSync(object).size > 0, `Missing or empty binary: ${object}`);
    }
    json("objects.json", { objects: [...objects], archives: [...archives], artifacts: built });
    const profiles = readdirSync(join(work, "profiles"))
      .filter(name => name.endsWith(".profraw")).map(name => join(work, "profiles", name));
    requireThat(profiles.length > 0 && profiles.every(path => statSync(path).size > 0),
      "Missing or empty raw coverage profiles.");
    save("profiles.txt", `${profiles.join("\n")}\n`);
    const merged = join(evidence, "coverage.profdata");
    run(profdata, ["merge", "--sparse", "--failure-mode=any", ...profiles, "-o", merged]);
    const [first, ...rest] = objects;
    const objectArgs = [first, ...rest.flatMap(path => ["-object", path]), `-instr-profile=${merged}`];
    run(cov, ["export", "-summary-only", ...objectArgs], "file-mappings.json");
    const mappings = JSON.parse(readFileSync(join(evidence, "file-mappings.json"), "utf8"));
    const inventoryPaths = new Set(packages.flatMap(pkg => pkg.sources));
    // --sources canonicalizes paths, unlike mappings with Cargo's unresolved ../ paths.
    const sources = mappings.data.flatMap(data => data.files).map(file => file.filename)
      .filter(path => existsSync(path) && inventoryPaths.has(realpathSync(path)));
    requireThat(sources.length > 0, "No authored product source has LLVM coverage mappings.");
    const sourcePattern = [...new Set(sources)].map(path => path.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
    const llvmArgs = [...objectArgs, `--include-filename-regex=^(${sourcePattern})$`];
    run(cov, ["export", ...llvmArgs], "coverage.json");
    run(cov, ["report", ...llvmArgs], "report.txt");
    run(cov, ["show", ...llvmArgs, "-show-line-counts-or-regions"], "annotated.txt");
    const exported = JSON.parse(readFileSync(join(evidence, "coverage.json"), "utf8"));
    const exportedPaths = new Set(exported.data.flatMap(data => data.files).map(file => realpathSync(file.filename)));
    requireThat(sources.every(path => exportedPaths.has(realpathSync(path))),
      "LLVM export omitted a mapped product source.");
    const summary = summarize(exported, packages);
    json("coverage-summary.json", summary);
    const lines = [`Coverage requirement: >=${minimum}% lines AND regions in each product crate and the workspace.`];
    for (const item of [{ name: "workspace", ...summary.overall }, ...summary.crates]) {
      lines.push(`${item.name}: ${metricNames.map(metric =>
        `${metric} ${item[metric].covered}/${item[metric].count} (${item[metric].percent.toFixed(4)}%)`).join("; ")}`);
    }
    lines.push(...summary.failures, `Result: ${summary.status}`, `Evidence: ${evidence}`);
    save("summary.txt", `${lines.join("\n")}\n`);
    console.log(lines.join("\n"));
    if (summary.failures.length) process.exitCode = 1;
  } catch (error) {
    const message = `Coverage failed: ${error.message}\nEvidence: ${evidence}\n`;
    save("failure.txt", message);
    console.error(message.trimEnd());
    process.exitCode = 1;
  } finally {
    // Only this invocation's UUID directory is removed. Reports and merged profiles remain.
    rmSync(work, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
