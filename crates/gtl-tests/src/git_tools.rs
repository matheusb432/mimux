//! The `git-tools` command under test: gtl's CLI, built in this package so its integration tests
//! can start it by path.

use std::process::exit;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    exit(gtl_cli::run(&args) as i32);
}
