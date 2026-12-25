//! `pear lsp`: run the language server, or install it for editors.

use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const HELP: &str = "\
Pear language server

Usage: pear lsp [serve]
       pear lsp install [OPTIONS]

  serve              Run the language server over standard input and output.
  install            Install `pear-lsp` and the VS Code extension.

Install options:
  --dir DIR          Install `pear-lsp` in DIR (default: next to `pear`).
  --vsix FILE        Install this Pear VS Code extension package.
  --no-editor        Do not install or check the VS Code extension.
  --force            Replace an existing `pear-lsp`.
  -h, --help         Show this help.
";

const EXTENSION_ID: &str = "darylcecile.pear-language";
const SERVER_NAME: &str = "pear-lsp";

struct InstallOptions {
    dir: Option<PathBuf>,
    vsix: Option<PathBuf>,
    editor: bool,
    force: bool,
}

pub fn run(arguments: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    match arguments.first().map(String::as_str) {
        None | Some("serve" | "--stdio") => serve(stderr),
        Some("--help" | "-h" | "help") => write_or_fail(stdout, HELP),
        Some("install") => match parse_install(&arguments[1..]) {
            Ok(None) => write_or_fail(stdout, HELP),
            Ok(Some(options)) => install(&options, stdout, stderr),
            Err(message) => usage(&message, stderr),
        },
        Some(command) => usage(
            &format!("Unknown lsp command: {command}. Use pear lsp --help."),
            stderr,
        ),
    }
}

/// Runs the language server; editors launch `pear-lsp` or `pear lsp`.
pub fn serve(stderr: &mut dyn Write) -> i32 {
    match pear_lsp::run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(stderr, "pear-lsp: {error}");
            3
        }
    }
}

fn write_or_fail(stdout: &mut dyn Write, text: &str) -> i32 {
    if stdout.write_all(text.as_bytes()).is_ok() {
        0
    } else {
        3
    }
}

fn usage(message: &str, stderr: &mut dyn Write) -> i32 {
    let _ = writeln!(stderr, "pear: {message}");
    2
}

fn parse_install(arguments: &[String]) -> Result<Option<InstallOptions>, String> {
    let mut options = InstallOptions {
        dir: None,
        vsix: None,
        editor: true,
        force: false,
    };
    let mut args = arguments.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|value| !value.starts_with("--"))
                .map(PathBuf::from)
                .ok_or_else(|| format!("Missing value after {arg}."))
        };
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--dir" => options.dir = Some(value()?),
            "--vsix" => options.vsix = Some(value()?),
            "--no-editor" => options.editor = false,
            "--force" => options.force = true,
            other => return Err(format!("Unknown option for lsp install: {other}.")),
        }
    }
    if !options.editor && options.vsix.is_some() {
        return Err("--vsix and --no-editor cannot be combined.".into());
    }
    Ok(Some(options))
}

fn install(options: &InstallOptions, stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    match install_server(options, stdout) {
        Ok(server) => {
            let mut code = 0;
            if options.editor
                && let Err(message) = install_editor(options, &server, stdout)
            {
                let _ = writeln!(stderr, "pear: {message}");
                code = 3;
            }
            code
        }
        Err(message) => {
            let _ = writeln!(stderr, "pear: {message}");
            3
        }
    }
}

fn server_file_name() -> String {
    format!("{SERVER_NAME}{}", env::consts::EXE_SUFFIX)
}

/// Places a working `pear-lsp` executable and returns its path.
fn install_server(options: &InstallOptions, stdout: &mut dyn Write) -> Result<PathBuf, String> {
    let pear = env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|error| format!("Cannot locate the pear executable: {error}"))?;
    let dir = match &options.dir {
        Some(dir) => dir.clone(),
        None => pear
            .parent()
            .ok_or("The pear executable has no parent directory.")?
            .to_path_buf(),
    };
    fs::create_dir_all(&dir)
        .map_err(|error| format!("Cannot create {}: {error}", dir.display()))?;
    let target = dir.join(server_file_name());
    let existing = target.exists() || fs::symlink_metadata(&target).is_ok();
    if existing && !options.force && verify_server(&target).is_ok() {
        let _ = writeln!(
            stdout,
            "pear-lsp is already installed at {}",
            target.display()
        );
    } else {
        if existing {
            fs::remove_file(&target)
                .map_err(|error| format!("Cannot replace {}: {error}", target.display()))?;
        }
        link_or_copy(&pear, &target)?;
        verify_server(&target)?;
        let _ = writeln!(stdout, "Installed pear-lsp at {}", target.display());
    }
    if !on_path(&dir) {
        let _ = writeln!(
            stdout,
            "Note: {} is not on PATH. Add it to PATH, or set the VS Code setting \
             `pear.serverPath` to {}.",
            dir.display(),
            target.display()
        );
    }
    Ok(target)
}

/// The `pear` executable runs the server when invoked under the `pear-lsp` name.
fn link_or_copy(pear: &Path, target: &Path) -> Result<(), String> {
    #[cfg(unix)]
    if std::os::unix::fs::symlink(pear, target).is_ok() {
        return Ok(());
    }
    if fs::hard_link(pear, target).is_ok() {
        return Ok(());
    }
    fs::copy(pear, target)
        .map(|_| ())
        .map_err(|error| format!("Cannot install {}: {error}", target.display()))
}

/// Runs an initialize/shutdown/exit exchange to confirm the server responds.
pub(crate) fn verify_server(server: &Path) -> Result<(), String> {
    let frame = |body: &str| format!("Content-Length: {}\r\n\r\n{body}", body.len());
    let input = [
        frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#),
        frame(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#),
        frame(r#"{"jsonrpc":"2.0","method":"exit"}"#),
    ]
    .concat();
    let mut child = Command::new(server)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Cannot start {}: {error}", server.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                return Err(format!("{} did not answer in time.", server.display()));
            }
        }
    }
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut output);
    }
    if output.contains("\"capabilities\"") && output.contains("\"pear-lsp\"") {
        Ok(())
    } else {
        Err(format!(
            "{} is not a working Pear language server.",
            server.display()
        ))
    }
}

fn on_path(dir: &Path) -> bool {
    let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    env::var_os("PATH").is_some_and(|path| {
        env::split_paths(&path).any(|entry| fs::canonicalize(&entry).unwrap_or(entry) == dir)
    })
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    let suffixes: &[&str] = if cfg!(windows) {
        &[".cmd", ".exe", ""]
    } else {
        &[""]
    };
    env::split_paths(&path).find_map(|dir| {
        suffixes
            .iter()
            .map(|suffix| dir.join(format!("{name}{suffix}")))
            .find(|candidate| candidate.is_file())
    })
}

/// Installs the VS Code extension through each available `code` command.
fn install_editor(
    options: &InstallOptions,
    server: &Path,
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let editors = ["code", "code-insiders"]
        .into_iter()
        .filter_map(find_on_path)
        .collect::<Vec<_>>();
    let vsix = options.vsix.clone().or_else(|| find_vsix(server));
    if let Some(vsix) = &vsix
        && !vsix.is_file()
    {
        return Err(format!("Cannot find {}.", vsix.display()));
    }
    if editors.is_empty() {
        let _ = writeln!(
            stdout,
            "VS Code's `code` command was not found. Install the Pear extension from \
             the release `pear-language-*.vsix`, or rerun with --no-editor."
        );
        return Ok(());
    }
    for editor in editors {
        let installed = Command::new(&editor)
            .arg("--list-extensions")
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|line| line.trim().eq_ignore_ascii_case(EXTENSION_ID))
            });
        let name = editor.file_stem().map_or_else(
            || editor.display().to_string(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        match &vsix {
            Some(vsix) if options.vsix.is_some() || !installed => {
                let status = Command::new(&editor)
                    .arg("--install-extension")
                    .arg(vsix)
                    .arg("--force")
                    .stdout(Stdio::null())
                    .status()
                    .map_err(|error| format!("Cannot run {name}: {error}"))?;
                if !status.success() {
                    return Err(format!("{name} could not install {}.", vsix.display()));
                }
                let _ = writeln!(stdout, "Installed the Pear extension in {name}.");
            }
            _ if installed => {
                let _ = writeln!(stdout, "The Pear extension is already installed in {name}.");
            }
            _ => {
                let _ = writeln!(
                    stdout,
                    "The Pear extension is not installed in {name}. Download \
                     `pear-language-*.vsix` from the matching release and run \
                     `pear lsp install --vsix FILE`."
                );
            }
        }
    }
    let _ = writeln!(
        stdout,
        "Reload VS Code windows to start the Pear language server."
    );
    Ok(())
}

/// A packaged extension shipped beside the toolkit or in the current directory.
fn find_vsix(server: &Path) -> Option<PathBuf> {
    let mut dirs = vec![];
    if let Some(bin) = server.parent() {
        dirs.push(bin.to_path_buf());
        if let Some(root) = bin.parent() {
            dirs.push(root.to_path_buf());
        }
    }
    if let Ok(current) = env::current_dir() {
        dirs.push(current);
    }
    dirs.into_iter().find_map(|dir| {
        let mut packages = fs::read_dir(dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("pear-language") && name.ends_with(".vsix")
                    })
            })
            .collect::<Vec<_>>();
        packages.sort();
        packages.pop()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_options_parse_and_reject_conflicts() {
        let options = parse_install(&["--dir".into(), "/tmp/bin".into(), "--force".into()])
            .unwrap()
            .unwrap();
        assert_eq!(options.dir, Some(PathBuf::from("/tmp/bin")));
        assert!(options.force && options.editor);
        assert!(parse_install(&["--vsix".into(), "a.vsix".into(), "--no-editor".into()]).is_err());
        assert!(parse_install(&["--dir".into()]).is_err());
        assert!(parse_install(&["--help".into()]).unwrap().is_none());
    }
}
