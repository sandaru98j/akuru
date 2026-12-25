use std::env;
use std::io::{self, Read};
use std::process;

use akuru::{Engine, Layout};

fn print_usage() {
    eprintln!(
        "akuru — Multi-language keyboard engine (EN / Sinhala Smart Wijesekara / DE / ES)

USAGE:
    akuru [-l <layout>] [TEXT...]
    echo \"fldfyduo\" | akuru -l si | wl-copy

OPTIONS:
    -l, --layout <en|si|de|es>   Select layout (default: si)
    -h, --help                   Show this help message
    -V, --version                Show version

EXAMPLES:
    akuru -l si \"fldfyduo\"       -> කොහොමද
    akuru -l si \"Y\\`S ,xld\"      -> ශ්‍රී ලංකා
    akuru -l de '\"uber Stra\"se'  -> über Straße
    akuru -l es \"ma~nana 'Arbol\" -> mañana Árbol"
    );
}

fn main() {
    let mut args = env::args().skip(1);
    let mut layout = Layout::Sinhala;
    let mut text_parts: Vec<String> = Vec::new();
    let mut parsing_flags = true;

    while let Some(arg) = args.next() {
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
                    let Some(val) = args.next() else {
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
