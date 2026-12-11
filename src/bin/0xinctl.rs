use std::env;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

fn socket_path() -> Result<PathBuf, String> {
    let runtime =
        env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| "XDG_RUNTIME_DIR is not set".to_string())?;
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "default".into());
    let safe_display = display.replace('/', "_");
    Ok(PathBuf::from(runtime).join(format!("0xin-control-{safe_display}.sock")))
}

fn events_socket_path() -> Result<PathBuf, String> {
    let runtime =
        env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| "XDG_RUNTIME_DIR is not set".to_string())?;
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "default".into());
    let safe_display = display.replace('/', "_");
    Ok(PathBuf::from(runtime).join(format!("0xin-events-{safe_display}.sock")))
}

const USAGE: &str = "usage: 0xinctl workspaces
       0xinctl windows
       0xinctl dispatch ACTION [ARGUMENT...]
       0xinctl events
       0xinctl quit
       0xinctl config-error
       0xinctl reload
       0xinctl wallpaper PATH
       0xinctl wallpaper clear
       0xinctl rotate NAME normal|90|180|270
       0xinctl scratchpad NAME
       0xinctl headless-output add WIDTHxHEIGHT
       0xinctl headless-output remove NAME
       0xinctl --version|-V
       0xinctl --help|-h

ACTION is any oxin.action name, with its argument after it:
  0xinctl dispatch workspace 3
  0xinctl dispatch focus left
  0xinctl dispatch move_to_workspace 2 follow=false
  0xinctl dispatch spawn foot -e htop";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn main() {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else {
        usage();
    };
    // Same as the compositor's: answerable without a running session, so a
    // script can report the installed version even when nothing is up.
    if command == "--version" || command == "-V" {
        println!("0xinctl {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if command == "--help" || command == "-h" {
        println!("{USAGE}");
        return;
    }
    // Stays connected and prints whatever the compositor pushes, instead of
    // sending a request — bypasses the request/response match entirely.
    if command == "events" {
        let path = events_socket_path().unwrap_or_else(|error| {
            eprintln!("0xinctl: {error}");
            std::process::exit(1);
        });
        let mut stream = UnixStream::connect(&path).unwrap_or_else(|error| {
            eprintln!("0xinctl: cannot connect to {}: {error}", path.display());
            std::process::exit(1);
        });
        std::io::copy(&mut stream, &mut std::io::stdout()).unwrap_or_else(|error| {
            eprintln!("0xinctl: events stream failed: {error}");
            std::process::exit(1);
        });
        return;
    }
    // Everything after `dispatch` is the action and its argument; the
    // compositor parses it, so this tool needn't know the action names.
    let request = if command == "dispatch" {
        let words: Vec<String> = args.collect();
        if words.is_empty() {
            usage();
        }
        format!("dispatch {}\n", words.join(" "))
    } else {
        match (command.as_str(), args.next(), args.next()) {
            ("quit", None, None) => "quit\n".to_string(),
            ("workspaces", None, None) => "workspaces\n".to_string(),
            ("windows", None, None) => "windows\n".to_string(),
            ("config-error", None, None) => "config-error\n".to_string(),
            ("reload", None, None) => "reload\n".to_string(),
            ("wallpaper", Some(argument), None) if argument == "clear" => {
                "wallpaper clear\n".to_string()
            }
            ("wallpaper", Some(argument), None) => format!("wallpaper {argument}\n"),
            ("scratchpad", Some(name), None) => format!("scratchpad {name}\n"),
            ("headless-output", Some(verb), Some(argument))
                if verb == "add" || verb == "remove" =>
            {
                format!("headless-output {verb} {argument}\n")
            }
            ("rotate", Some(name), Some(transform))
                if matches!(transform.as_str(), "normal" | "90" | "180" | "270") =>
            {
                format!("rotate {name} {transform}\n")
            }
            _ => usage(),
        }
    };
    let path = socket_path().unwrap_or_else(|error| {
        eprintln!("0xinctl: {error}");
        std::process::exit(1);
    });
    let mut stream = UnixStream::connect(&path).unwrap_or_else(|error| {
        eprintln!("0xinctl: cannot connect to {}: {error}", path.display());
        std::process::exit(1);
    });
    stream
        .write_all(request.as_bytes())
        .unwrap_or_else(|error| {
            eprintln!("0xinctl: failed to send request: {error}");
            std::process::exit(1);
        });
    stream.shutdown(std::net::Shutdown::Write).ok();

    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .unwrap_or_else(|error| {
            eprintln!("0xinctl: failed to read response: {error}");
            std::process::exit(1);
        });
    print!("{response}");
    if !response.starts_with("ok") {
        std::process::exit(1);
    }
}
