fn main() -> std::process::ExitCode {
    // `pear lsp install` links `pear-lsp` to this executable.
    let invoked_as_server = std::env::args_os()
        .next()
        .map(std::path::PathBuf::from)
        .and_then(|path| path.file_stem().map(|stem| stem.to_owned()))
        .is_some_and(|stem| stem == "pear-lsp");
    if invoked_as_server {
        return std::process::ExitCode::from(
            pear_cli::lsp::serve(&mut std::io::stderr().lock()) as u8
        );
    }
    let arguments = match std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(arguments) => arguments,
        Err(_) => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr().lock(),
                "pear: Command arguments must use UTF-8."
            );
            return std::process::ExitCode::from(2);
        }
    };
    std::process::ExitCode::from(pear_cli::run_cli(&arguments) as u8)
}
