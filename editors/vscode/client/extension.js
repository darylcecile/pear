const fs = require("fs");
const os = require("os");
const path = require("path");
const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");

const SERVER = process.platform === "win32" ? "pear-lsp.exe" : "pear-lsp";
const PEAR = process.platform === "win32" ? "pear.exe" : "pear";

let client;

function findOnPath(name) {
  for (const dir of (process.env.PATH || "").split(path.delimiter)) {
    if (!dir) continue;
    const candidate = path.join(dir, name);
    if (fs.existsSync(candidate)) return candidate;
  }
  return undefined;
}

// Resolution order: an explicit setting, `pear-lsp` on PATH or in a common
// install directory, then `pear lsp` from the Pear CLI.
function resolveServer() {
  const configured = vscode.workspace.getConfiguration("pear").get("serverPath", "");
  if (configured && configured !== "pear-lsp") {
    return { command: configured, args: [] };
  }
  const home = os.homedir();
  const candidates = [
    findOnPath(SERVER),
    path.join(home, ".cargo", "bin", SERVER),
    path.join(home, ".local", "bin", SERVER),
    path.join(home, ".pear", "bin", SERVER)
  ];
  const server = candidates.find((candidate) => candidate && fs.existsSync(candidate));
  if (server) return { command: server, args: [] };
  const pear = findOnPath(PEAR);
  if (pear) return { command: pear, args: ["lsp"] };
  return undefined;
}

async function start(context) {
  const server = resolveServer();
  if (!server) {
    const choice = await vscode.window.showErrorMessage(
      "The Pear language server was not found. Run `pear lsp install`, or set `pear.serverPath`.",
      "Open Settings"
    );
    if (choice === "Open Settings") {
      vscode.commands.executeCommand("workbench.action.openSettings", "pear.serverPath");
    }
    return;
  }
  const workspace = vscode.workspace.workspaceFolders?.[0];
  const serverOptions = {
    command: server.command,
    args: server.args,
    options: { cwd: workspace?.uri.fsPath }
  };
  const clientOptions = {
    documentSelector: [{ scheme: "file", language: "pear" }],
    synchronize: {
      fileEvents: vscode.workspace.createFileSystemWatcher("**/*.pr")
    },
    outputChannelName: "Pear Language Server"
  };
  client = new LanguageClient("pearLanguageServer", "Pear Language Server", serverOptions, clientOptions);
  context.subscriptions.push(client);
  try {
    await client.start();
  } catch (error) {
    client = undefined;
    vscode.window.showErrorMessage(
      `The Pear language server failed to start (${server.command}): ${error.message ?? error}. Run \`pear lsp install\`.`
    );
  }
}

function activate(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand("pear.restartServer", async () => {
      if (client) {
        const previous = client;
        client = undefined;
        await previous.stop().catch(() => undefined);
      }
      await start(context);
    }),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration("pear.serverPath")) {
        vscode.commands.executeCommand("pear.restartServer");
      }
    })
  );
  return start(context);
}

function deactivate() {
  return client?.stop();
}

module.exports = { activate, deactivate };
