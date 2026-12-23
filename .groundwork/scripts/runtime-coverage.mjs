import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const [root, input, output] = process.argv.slice(2);
const report = JSON.parse(zlib.gunzipSync(fs.readFileSync(input)));
const sources = fs.readdirSync(path.join(root, "runtime")).filter(name => name.endsWith(".c"));
const files = sources.map(name => {
  const expected = path.join(root, "runtime", name);
  const file = report.files.find(file => path.resolve(report.current_working_directory, file.file) === expected);
  if (!file) throw new Error(`Missing C implementation coverage: ${expected}`);
  const lines = file.lines;
  const hit = lines.filter(line => line.count > 0).length;
  const branches = lines.flatMap(line => line.branches ?? []);
  const functions = file.functions;
  return {
    path: `runtime/${name}`,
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
if (percent < 95 || files.some(file => file.lines.percent < 95)) {
  throw new Error(`C runtime line coverage ${percent.toFixed(2)}% is below 95%`);
}
