mod cli;
mod lsp;
mod model;
mod review;
mod scanner;
mod storage;
mod util;
mod workspace;

fn main() {
    if let Err(error) = cli::run(std::env::args().skip(1).collect()) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
