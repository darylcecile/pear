const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");

let client;

function activate(context) {
  const command = vscode.workspace.getConfiguration("pear").get("serverPath", "pear-lsp");
  const workspace = vscode.workspace.workspaceFolders?.[0];
  const serverOptions = {
    command,
    args: [],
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
  return client.start();
}

function deactivate() {
  return client?.stop();
}

module.exports = { activate, deactivate };
