// Release builds open no console window on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match nisdive_policyd::parse_args(args) {
        nisdive_policyd::Args::Help => {
            eprintln!("usage: nisdive-policyd --home DIR --lane LANE");
            0
        }
        nisdive_policyd::Args::Error(message) => {
            eprintln!("{message}");
            2
        }
        nisdive_policyd::Args::Run(opts) => nisdive_policyd::serve(opts),
    };
    std::process::exit(code);
}
