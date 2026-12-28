import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const [root, input, output] = process.argv.slice(2);
function readLlvmGcov(text) {
  const files = [];
  let file;
  for (const record of text.split("\n")) {
    const colon = record.indexOf(":");
    const value = record.slice(colon + 1);
    switch (record.slice(0, colon)) {
      case "file":
        file = { file: value, lines: [], branches: [], functions: [] };
        files.push(file);
        break;
      case "lcount": {
        const [line, count] = value.split(",").map(Number);
        file.lines.push({ line_number: line, count });
        break;
      }
      case "branch": {
        const [, status] = value.split(",");
        file.branches.push({ count: Number(status === "taken") });
        break;
      }
      case "function": {
        const [, count] = value.split(",");
        file.functions.push({ execution_count: Number(count) });
        break;
      }
    }
  }
  return { current_working_directory: root, files };
}

const raw = fs.readFileSync(input);
const report = input.endsWith(".gz") ? JSON.parse(zlib.gunzipSync(raw)) : readLlvmGcov(raw.toString("utf8"));
const sources = fs.readdirSync(path.join(root, "runtime"))
  .filter(name => name.endsWith(".c")).map(name => `runtime/${name}`);
sources.push("runtime/ui/bindings.c");
const files = sources.map(name => {
  const expected = path.resolve(root, name);
  const file = report.files.find(file => path.resolve(report.current_working_directory, file.file) === expected);
  if (!file?.lines.length) throw new Error(`Missing C implementation coverage: ${expected}`);
  const lines = file.lines;
  const hit = lines.filter(line => line.count > 0).length;
  const branches = file.branches ?? lines.flatMap(line => line.branches ?? []);
  const functions = file.functions;
  return {
    path: name,
    lines: { hit, total: lines.length, percent: hit / lines.length * 100 },
    branches: { hit: branches.filter(branch => branch.count > 0).length, total: branches.length },
    functions: { hit: functions.filter(fn => fn.execution_count > 0).length, total: functions.length },
    uncovered: lines.filter(line => line.count === 0).map(line => line.line_number),
  };
});
const total = files.reduce((sum, file) => sum + file.lines.total, 0);
const hit = files.reduce((sum, file) => sum + file.lines.hit, 0);
const percent = total ? hit / total * 100 : 0;
fs.writeFileSync(output, JSON.stringify({ version: 1, files, totals: { hit, total, percent }, exclusions: [] }, null, 2) + "\n");
for (const file of files) {
  console.log(`${file.path}: ${file.lines.percent.toFixed(2)}% lines (${file.lines.hit}/${file.lines.total}), ` +
    `${file.branches.hit}/${file.branches.total} branches, ${file.functions.hit}/${file.functions.total} functions`);
}
const below = files.filter(file => file.lines.hit * 100 < file.lines.total * 95);
if (hit * 100 < total * 95 || below.length) {
  const failures = below.map(file => file.path).join(", ");
  throw new Error(`C runtime line coverage must reach 95% per file and overall (total ${percent.toFixed(2)}%; files below 95%: ${failures || "none"})`);
}
