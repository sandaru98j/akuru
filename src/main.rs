use std::env;
use std::io::{self, Read};
use std::process;

use akuru::{Engine, Layout, daemon, ipc};

fn print_usage() {
    eprintln!(
        "akuru — Lightweight multi-language keyboard switcher for Arch Linux / Wayland
(EN / Sinhala Smart Wijesekara / DE / ES)

USAGE:
    akuru daemon                 Run the Wayland input-method daemon (Hyprland)
    akuru toggle                 Cycle layout: EN -> සි -> DE -> ES -> EN
    akuru set <en|si|de|es>      Switch directly to a layout
    akuru status                 Print current layout as Waybar JSON
    akuru waybar                 Stream live Waybar JSON (for Waybar custom module)
    akuru [-l <layout>] [TEXT]   CLI converter mode (reads stdin if TEXT omitted)

OPTIONS:
    -l, --layout <en|si|de|es>   Select layout for CLI converter mode (default: si)
    -h, --help                   Show this help message
    -V, --version                Show version

EXAMPLES:
    akuru -l si \"fldfyduo\"       -> කොහොමද
    akuru -l si 'Y`S ,xld'       -> ශ්‍රී ලංකා
    akuru -l de '\"uber Stra\"se'  -> über Straße
    akuru -l es \"ma~nana 'Arbol\" -> mañana Árbol"
    );
}

fn run_ipc_command(command: &str) {
    let path = ipc::socket_path();
    match ipc::send_command(&path, command) {
        Ok(reply) => {
            if let Some(err) = reply.strip_prefix("error: ") {
                eprintln!("akuru: {err}");
                process::exit(1);
            }
            println!("{reply}");
        }
        Err(e) => {
            eprintln!(
                "akuru: could not reach daemon at {} ({e})\nHint: start it with `akuru daemon`",
                path.display()
            );
            process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    if let Some(first) = args.first().map(String::as_str) {
        match first {
            "-h" | "--help" => {
                print_usage();
                return;
            }
            "-V" | "--version" => {
                println!("akuru {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "daemon" => {
                if let Err(e) = daemon::run() {
                    eprintln!("akuru daemon error: {e}");
                    process::exit(1);
                }
                return;
            }
            "toggle" => {
                run_ipc_command("toggle");
                return;
            }
            "status" => {
                run_ipc_command("status");
                return;
            }
            "waybar" => {
                let path = ipc::socket_path();
                if let Err(e) = ipc::run_waybar_watcher(&path) {
                    eprintln!("akuru waybar error: {e}");
                    process::exit(1);
                }
                return;
            }
            "set" => {
                let Some(layout_arg) = args.get(1) else {
                    eprintln!("error: usage: akuru set <en|si|de|es>");
                    process::exit(2);
                };
                match layout_arg.parse::<Layout>() {
                    Ok(layout) => run_ipc_command(&format!("set {}", layout.code())),
                    Err(e) => {
                        eprintln!("error: {e}");
                        process::exit(2);
                    }
                }
                return;
            }
            _ => {}
        }
    }

    // Fallback: CLI converter mode (`akuru [-l <layout>] [TEXT...]`)
    let mut iter = args.into_iter();
    let mut layout = Layout::Sinhala;
    let mut text_parts: Vec<String> = Vec::new();
    let mut parsing_flags = true;

    while let Some(arg) = iter.next() {
        if parsing_flags {
            match arg.as_str() {
                "-h" | "--help" => {
                    print_usage();
                    return;
                }
                "-V" | "--version" => {
                    println!("akuru {}", env!("CARGO_PKG_VERSION"));
                    return;
                }
                "-l" | "--layout" => {
                    let Some(val) = iter.next() else {
                        eprintln!("error: missing value for {arg}");
                        process::exit(2);
                    };
                    match val.parse::<Layout>() {
                        Ok(l) => layout = l,
                        Err(e) => {
                            eprintln!("error: {e}");
                            process::exit(2);
                        }
                    }
                    continue;
                }
                "--" => {
                    parsing_flags = false;
                    continue;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown option '{flag}' (use --help)");
                    process::exit(2);
                }
                _ => {}
            }
        }
        text_parts.push(arg);
    }

    let input = if !text_parts.is_empty() {
        text_parts.join(" ")
    } else {
        let mut buf = String::new();
        if let Err(e) = io::stdin().read_to_string(&mut buf) {
            eprintln!("error reading stdin: {e}");
            process::exit(1);
        }
        buf
    };

    let mut engine = Engine::with_layout(layout);
    print!("{}", engine.convert_str(&input));
}
