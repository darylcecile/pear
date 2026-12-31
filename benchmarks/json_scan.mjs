// Run from the project root with a baseline compiler and the local compiler.
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const dir = ".groundwork/tmp/json-scan";
mkdirSync(dir, { recursive: true });
const [before, after, previous] = process.argv.slice(2);
if (!after) throw Error("usage: node benchmarks/json_scan.mjs BEFORE AFTER [PREVIOUS]");
const document = `let doc = try json.document_with(line, 128, "last")
  let root = json.root(doc)`;
const service = `let request = try json.field_at(doc, root, "request")
  let service = try json.field_at(doc, request, "service")`;
const fields = `${document}
  let status = try json.field_at(doc, root, "status")
  if (try json.int_at(doc, status)) >= 400 {
    let id = try json.field_at(doc, root, "id")
    ${service}`;
const selection = `let values = try json.select_paths(line, paths, 128, "last")
  if (try values[2].to_int()) >= 400 {`;
function projection(mode) {
  const write = (key, i) => mode === "paths" ? `builder.append(mut out, values[${i}])`
    : mode === "direct" ? `try json.write_at(mut out, doc, ${key})`
    : `builder.append(mut out, try json.emit_at(doc, ${key}))`;
  return String.raw`${mode === "paths" ? selection : fields}
    builder.append(mut out, "{\"id\":")
    ${write("id", 0)}
    builder.append(mut out, ",\"service\":")
    ${write("service", 1)}
    builder.append(mut out, ",\"status\":")
    ${write("status", 2)}
    builder.append(mut out, "}\n")
  }`;
}
const original = {
  cursor: projection("cursor"),
  raw: `${document}\n  ${service}\n  builder.append(mut out, try json.string_at(doc, service))`,
  validate: `let doc = try json.document(line)
  builder.append(mut out, try json.kind_at(doc, json.root(doc)))`,
  compact: `builder.append(mut out, try json.stringify(try json.parse(line)))`,
};
const candidate = {
  ...original, direct: projection("direct"), paths: projection("paths"),
  decoded: `${document}\n  ${service}\n  try json.write_string_at(mut out, doc, service)`,
  minify: `builder.append(mut out, try json.minify(line, 128, "last"))`,
};
function run(exe, args, input) {
  const start = performance.now();
  const result = spawnSync(exe, args, { input, maxBuffer: 8 << 20, timeout: 120000 });
  const ms = performance.now() - start;
  if (result.status !== 0 || result.error)
    throw Error(`${exe} ${args}: ${result.error ?? result.stderr}\n${result.stdout?.toString().slice(0, 500)}`);
  return { ms, output: result.stdout };
}
const builds = [["before", before, original], ["after", after, candidate]];
if (previous) builds.push(["previous", previous, candidate]);
for (const [name, compiler, modes] of builds) {
  const file = `${dir}/${name}`;
  const loops = Object.entries(modes).map(([mode, body]) => `
if mode == "${mode}" {
  repeat 10000 {
    let line = try cli.read_line()
    ${body}
    ${["cursor", "direct", "paths"].includes(mode) ? "" : 'builder.append(mut out, "\\n")'}
  }
}`).join("\n");
  writeFileSync(`${file}.pr`, `import std.cli as cli
import std.json as json
import std.builder as builder
let mode = cli.args()[0]
let paths = [["id"], ["request", "service"], ["status"]]
var out = builder.create()
${loops}
try cli.write_stdout(builder.drain_bytes(mut out))
`);
  run(compiler, ["compile", `${file}.pr`, "-O", "3", "-o", file]);
}
const report = {};
const arrays = {
  array: JSON.stringify(Array.from({ length: 64 }, (_, i) => i)),
  spaced: "[ 0 , 1.20e+2 , -3 , true , null , false , \"text\" ]",
  nested: '[[],[0,{"a":[1,2]}],["é","\\\\","\\u0061"],null]',
  large: JSON.stringify(Array.from({ length: 256 }, (_, i) => i)),
};
for (const rate of [0, 40, 100, "escaped", ...Object.keys(arrays)]) {
  const records = Array.from({ length: 10000 }, (_, id) => ({
    id, request: { service: ["search", "billing", "catalog"][id % 3], path: `/api/items/${id % 700}` },
    status: rate === 40 ? [200, 201, 404, 204, 503][id % 5] : rate ? 404 : 200,
    duration_ms: id % 153, cached: id % 2 === 0,
  }));
  const lines = xs => Buffer.from(xs.map(x => x + "\n").join(""));
  if (rate === "escaped")
    for (const x of records) x.request.service = 'prefix "text"\n'.repeat(10);
  const input = arrays[rate] ? lines(records.map(() => arrays[rate]))
    : lines(records.map(x => JSON.stringify(x).replace(/[:,]/g, "$& ")));
  const filtered = lines(records.filter(x => x.status >= 400)
    .map(({ id, request, status }) => JSON.stringify({ id, service: request.service, status })));
  const raw = lines(records.map(x => x.request.service));
  const compact = lines(records.map(x => JSON.stringify(x)));
  const kinds = lines(records.map(() => arrays[rate] ? "list" : "map"));
  const modes = arrays[rate] ? ["before/validate", "after/validate"] :
    rate === "escaped" ? ["before/raw", "after/raw", "after/decoded"] :
    ["before/cursor", "after/cursor", "after/direct", "after/paths"];
  if (rate === 40) modes.push("before/raw", "after/raw", "after/decoded", "before/compact", "after/compact", "after/minify");
  if (rate === 40) modes.push("before/validate", "after/validate");
  const order = modes.flatMap(key => previous && key.startsWith("after/")
    ? [key, key.replace("after/", "previous/")] : [key]);
  for (let trial = 0; trial <= 10; trial++) {
    for (const key of order) {
      const [binary, mode] = key.split("/");
      const { ms, output } = run(`${dir}/${binary}`, [mode], input);
      const expected = mode === "validate" ? kinds : ["raw", "decoded"].includes(mode) ? raw :
        ["compact", "minify"].includes(mode) ? compact : filtered;
      if (!output.equals(expected)) throw Error(`${key}: incorrect output ${output.subarray(0, 140)}`);
      const label = typeof rate === "number" ? `${rate}%` : rate;
      const row = report[`${label} ${key}`] ??= { bytes: expected.length, samples: [] };
      if (trial) row.samples.push(ms);
    }
    order.reverse();
  }
}
for (const [key, row] of Object.entries(report)) {
  const times = [...row.samples].sort((a, b) => a - b);
  row.median = (times[4] + times[5]) / 2;
  console.log(key, row.median.toFixed(2), "ms");
}
writeFileSync(`${dir}/results.json`, JSON.stringify(report, null, 2));
