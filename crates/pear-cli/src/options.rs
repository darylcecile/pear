use pear_core::contracts::{BuildOptions, CheckOptions, Target};
use std::{collections::BTreeSet, fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Check,
    Expand,
    Test,
    Run,
    Compile,
    Lint,
    Format,
    Help,
    Version,
}

pub(crate) struct Options {
    pub command: Command,
    pub json: bool,
    pub check: CheckOptions,
    pub build: BuildOptions,
    pub format_check: bool,
    pub format_stdout: bool,
    pub arguments: Vec<String>,
    inputs: Vec<PathBuf>,
}

impl Options {
    pub fn parse(arguments: &[String]) -> Result<Self, String> {
        let command = match arguments.first().map(String::as_str) {
            None | Some("--help" | "-h" | "help") => Command::Help,
            Some("--version" | "-V") => Command::Version,
            Some("check") => Command::Check,
            Some("expand") => Command::Expand,
            Some("test") => Command::Test,
            Some("run") => Command::Run,
            Some("compile") => Command::Compile,
            Some("lint") => Command::Lint,
            Some("fmt") => Command::Format,
            Some(command) => return Err(format!("Unknown command: {command}. Use pear --help.")),
        };
        let mut result = Self {
            command,
            json: false,
            check: CheckOptions::default(),
            build: BuildOptions::default(),
            format_check: false,
            format_stdout: false,
            arguments: vec![],
            inputs: vec![],
        };
        let mut args = arguments.iter().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--help" | "-h" => result.command = Command::Help,
                "--json" => result.json = true,
                "--proof-limit" => {
                    result.check.proof_limit = number(value(&mut args, arg)?, arg)?;
                }
                "--no-cache" => result.check.cache_dir = None,
                "--cache-dir" => {
                    let path = PathBuf::from(value(&mut args, arg)?);
                    result.check.cache_dir = Some(path.clone());
                    result.build.cache_dir = path;
                }
                "--search-path" | "-I" => {
                    result
                        .check
                        .search_paths
                        .push(value(&mut args, arg)?.into());
                }
                "--target" => {
                    require(command == Command::Compile, "--target requires compile")?;
                    result.build.target = match value(&mut args, arg)?.as_str() {
                        "native" => Target::Native,
                        "wasm" => Target::Wasm,
                        target => {
                            return Err(format!("Unknown target: {target}. Use native or wasm."));
                        }
                    };
                }
                "--output" | "-o" => {
                    require(command == Command::Compile, "--output requires compile")?;
                    result.build.output = Some(value(&mut args, arg)?.into());
                }
                "--record" => {
                    require(command == Command::Run, "--record requires run")?;
                    let path = value(&mut args, arg)?;
                    result.build.record_path = Some(
                        if path.ends_with(".json") {
                            path.clone()
                        } else {
                            format!("{path}.json")
                        }
                        .into(),
                    );
                }
                "--optimize" | "-O" => {
                    require(
                        matches!(command, Command::Run | Command::Compile),
                        "--optimize requires run or compile",
                    )?;
                    result.build.optimize = number(value(&mut args, arg)?, arg)?;
                }
                "--debug" => {
                    require(
                        matches!(command, Command::Run | Command::Compile),
                        "--debug requires run or compile",
                    )?;
                    result.build.debug = true;
                }
                "--check" => {
                    require(command == Command::Format, "--check requires fmt")?;
                    result.format_check = true;
                }
                "--stdout" => {
                    require(command == Command::Format, "--stdout requires fmt")?;
                    result.format_stdout = true;
                }
                "--" => {
                    if command == Command::Run {
                        result.arguments.extend(args.cloned());
                    } else {
                        result.inputs.extend(args.map(PathBuf::from));
                    }
                    break;
                }
                flag if flag.starts_with('-') => return Err(format!("Unknown option: {flag}.")),
                path => result.inputs.push(path.into()),
            }
        }
        result.check.validate().map_err(String::from)?;
        result.build.validate().map_err(String::from)?;
        require(
            !(result.format_check && result.format_stdout),
            "--check and --stdout cannot be combined",
        )?;
        Ok(result)
    }

    pub fn paths(&self) -> Result<Vec<PathBuf>, String> {
        let single = matches!(self.command, Command::Run | Command::Compile) || self.format_stdout;
        let mut paths = vec![];
        let inputs = if self.inputs.is_empty() {
            if single && PathBuf::from("main.pr").is_file() {
                vec![PathBuf::from("main.pr")]
            } else {
                vec![PathBuf::from(".")]
            }
        } else {
            self.inputs.clone()
        };
        for path in inputs {
            if path.is_dir() {
                let entries = fs::read_dir(&path)
                    .map_err(|error| format!("Cannot list {}: {error}", path.display()))?;
                for entry in entries {
                    let entry =
                        entry.map_err(|error| format!("Cannot read directory entry: {error}"))?;
                    let file = entry.path();
                    if file.extension().is_some_and(|extension| extension == "pr") && file.is_file()
                    {
                        paths.push(file);
                    }
                }
            } else {
                paths.push(path);
            }
        }
        paths.sort();
        let mut seen = BTreeSet::new();
        paths.retain(|path| seen.insert(path.canonicalize().unwrap_or_else(|_| path.clone())));
        require(
            paths.iter().all(|path| path.to_str().is_some()),
            "Source file paths must use UTF-8.",
        )?;
        require(
            self.command == Command::Test || !paths.is_empty(),
            "No .pr source file found. Supply a file path.",
        )?;
        require(
            !single || paths.len() == 1,
            "This command requires exactly one source file.",
        )?;
        Ok(paths)
    }
}

fn value<'a>(
    args: &mut impl Iterator<Item = &'a String>,
    flag: &str,
) -> Result<&'a String, String> {
    args.next()
        .filter(|value| !value.starts_with("--"))
        .ok_or_else(|| format!("Missing value after {flag}."))
}

fn number<T: std::str::FromStr>(value: &str, flag: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("Invalid number for {flag}: {value}."))
}

fn require(condition: bool, message: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}
