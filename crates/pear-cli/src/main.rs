fn main() -> std::process::ExitCode {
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
