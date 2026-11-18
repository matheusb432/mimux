use std::process::exit;

fn main() {
    gtl_stage_trace::mark!("client.main");
    let args: Vec<String> = std::env::args().skip(1).collect();
    exit(gtl_cli::run(&args) as i32);
}
