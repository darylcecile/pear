// Runs inside the VS Code extension host that test/run.js launches.
const assert = require("node:assert/strict");
const vscode = require("vscode");

const DEADLINE_MS = 60_000;

// pear-lsp publishes diagnostics after it analyses an opened document.
function analysed(uri) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`pear-lsp sent no diagnostics for ${uri.fsPath}`)),
      DEADLINE_MS
    );
    const listener = vscode.languages.onDidChangeDiagnostics(({ uris }) => {
      if (!uris.some((changed) => changed.toString() === uri.toString())) return;
      clearTimeout(timer);
      listener.dispose();
      resolve();
    });
  });
}

async function openFixture() {
  // Set the path before the extension activates, so it cannot pick another pear-lsp.
  await vscode.workspace
    .getConfiguration("pear")
    .update("serverPath", process.env.PEAR_LSP, vscode.ConfigurationTarget.Global);
  const uri = vscode.Uri.joinPath(vscode.workspace.workspaceFolders[0].uri, "app.pr");
  const ready = analysed(uri);
  const document = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(document);
  await ready;
  // The checks below mean nothing if the fixture does not type-check.
  assert.deepEqual(vscode.languages.getDiagnostics(uri), []);
  return document;
}

// The position of `|` in a marker such as "var |count".
function at(document, marker) {
  const offset = document.getText().indexOf(marker.replace("|", ""));
  assert.notEqual(offset, -1, `fixture does not contain ${marker}`);
  return document.positionAt(offset + marker.indexOf("|"));
}

const checks = {
  async "completion in a view lists std.ui widgets"(document) {
    const list = await vscode.commands.executeCommand(
      "vscode.executeCompletionItemProvider",
      document.uri,
      at(document, "|Text(")
    );
    // The fixture never uses Checkbox, so only the server can suggest it.
    const checkbox = list.items.find((item) => item.label === "Checkbox");
    assert.match(checkbox?.detail ?? "", /^view Checkbox\(/);
  },

  async "hover on a widget shows its signature"(document) {
    const hovers = await vscode.commands.executeCommand(
      "vscode.executeHoverProvider",
      document.uri,
      at(document, "Butt|on(")
    );
    const text = hovers.flatMap((hover) => hover.contents.map((content) => content.value)).join("\n");
    assert.match(text, /view Button\(label: String/);
  },

  async "rename of view state updates every use"(document) {
    const edit = await vscode.commands.executeCommand(
      "vscode.executeDocumentRenameProvider",
      document.uri,
      at(document, "var |count"),
      "total"
    );
    const edits = edit
      .get(document.uri)
      .map(({ range, newText }) => [document.offsetAt(range.start), document.getText(range), newText])
      .sort(([a], [b]) => a - b);
    const uses = [...document.getText().matchAll(/\bcount\b/g)].map(({ index }) => [index, "count", "total"]);
    assert.equal(uses.length, 3);
    assert.deepEqual(edits, uses);
  }
};

exports.run = async function run() {
  const document = await openFixture();
  for (const [name, check] of Object.entries(checks)) {
    await check(document);
    console.log(`ok - ${name}`);
  }
  console.log(`${Object.keys(checks).length}/${Object.keys(checks).length} live VS Code checks passed`);
};
