// Starts a real VS Code with this extension and a real pear-lsp, then runs test/live.js.
// PEAR_LSP selects the server. The default is the debug build of this checkout.
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { runTests } = require("@vscode/test-electron");

const root = path.resolve(__dirname, "..");
const server = path.resolve(process.env.PEAR_LSP || path.join(root, "../../target/debug/pear-lsp"));
// VS Code opens Unix sockets in its user data and temporary directories, and macOS limits
// a socket path to 103 bytes. A deep checkout is too long, so both use a short directory.
const checkout = createHash("sha256").update(root).digest("hex").slice(0, 8);
const scratch = path.join(os.homedir(), ".cache", "pear-vscode-test", checkout);

async function main() {
  if (!fs.existsSync(server)) {
    throw new Error(`pear-lsp not found at ${server}. Run \`cargo build --locked -p pear-lsp\`.`);
  }
  // Each run starts from empty settings and no restored editors.
  fs.rmSync(scratch, { recursive: true, force: true });
  fs.mkdirSync(path.join(scratch, "tmp"), { recursive: true });
  await runTests({
    version: "1.151.1",
    extensionDevelopmentPath: root,
    extensionTestsPath: path.join(__dirname, "live.js"),
    extensionTestsEnv: { PEAR_LSP: server, TMPDIR: path.join(scratch, "tmp") },
    launchArgs: [
      path.join(__dirname, "fixture"),
      "--disable-extensions",
      // Keep the developer's login shell environment out of the test.
      "--force-disable-user-env",
      `--user-data-dir=${path.join(scratch, "data")}`
    ]
  });
  // A failed run keeps the directory for its logs.
  fs.rmSync(scratch, { recursive: true, force: true });
}

main().catch((error) => {
  console.error(error.message ?? error);
  process.exit(1);
});
