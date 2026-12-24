fn main() {
    if let Err(error) = pear_lsp::run() {
        eprintln!("pear-lsp: {error}");
        std::process::exit(1);
    }
}
