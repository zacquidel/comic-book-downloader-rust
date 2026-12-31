mod ui;

use comic_book_downloader::downloader::Downloader;
use comic_book_downloader::flicker::{self, DEFAULT_BIND, FlickerConfig};
use comic_book_downloader::index::DOWNLOAD_DIR;
use std::env;
use std::fs;
use std::process;

fn print_usage() {
    println!("Comic Book Downloader (Rust)\n");
    println!("Usage:");
    println!("  comic-book-downloader");
    println!("      Launch the interactive terminal CLI.\n");
    println!("  comic-book-downloader flicker [--bind ADDR] [--key SECRET] [--name NAME]");
    println!("      Run as a Flicker custom source connector (GET /hello, POST /search, GET /files/<id>).");
    println!("      Defaults: --bind {DEFAULT_BIND}, --name GetComics");
    println!("      Optional env var: FLICKER_CONNECTOR_KEY (used if --key is not passed).");
}

fn parse_flicker_args(args: &[String]) -> Result<FlickerConfig, String> {
    let mut cfg = FlickerConfig {
        key: env::var("FLICKER_CONNECTOR_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty()),
        ..FlickerConfig::default()
    };

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("Missing value for --bind".to_string());
                };
                cfg.bind = val.clone();
            }
            "--key" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("Missing value for --key".to_string());
                };
                cfg.key = Some(val.clone());
            }
            "--name" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err("Missing value for --name".to_string());
                };
                cfg.name = val.clone();
            }
            "-h" | "--help" => {
                print_usage();
                process::exit(0);
            }
            other => {
                return Err(format!("Unknown argument: {other}"));
            }
        }
        i += 1;
    }

    Ok(cfg)
}

fn main() {
    if let Err(e) = ctrlc::set_handler(|| {
        println!("\n\nExiting...");
        process::exit(0);
    }) {
        eprintln!("Warning: failed to register Ctrl+C handler: {e}");
    }

    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(first) = args.first().map(String::as_str) {
        match first {
            "flicker" => match parse_flicker_args(&args[1..]) {
                Ok(cfg) => {
                    if let Err(e) = flicker::serve(cfg) {
                        eprintln!("Flicker connector failed: {e:#}");
                        process::exit(1);
                    }
                    return;
                }
                Err(msg) => {
                    eprintln!("{msg}\n");
                    print_usage();
                    process::exit(2);
                }
            },
            "-h" | "--help" | "help" => {
                print_usage();
                return;
            }
            other => {
                eprintln!("Unknown command: {other}\n");
                print_usage();
                process::exit(2);
            }
        }
    }

    if let Err(e) = fs::create_dir_all(DOWNLOAD_DIR) {
        eprintln!("Failed to create '{DOWNLOAD_DIR}' directory: {e}");
        process::exit(1);
    }

    let dl = match Downloader::new() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Initialization failed: {e}");
            process::exit(1);
        }
    };

    loop {
        ui::clear();
        println!("Welcome\nPress Ctrl+C at any time to exit");

        let option = ui::prompt(
            "\nWhat are you looking for?\n1. Search comic\n2. Search Series\n\nChoice (1/2): ",
        )
        .trim()
        .to_string();

        match option.as_str() {
            "1" => {
                let comic =
                    ui::prompt("\nWhat is the name of the comic you want to download?: ")
                        .trim()
                        .to_string();
                if !comic.is_empty() {
                    ui::download_issue(&dl, &comic);
                }
            }
            "2" => {
                let comic = ui::prompt(
                    "\nWhat is the name of the comic series you want to download?: ",
                )
                .trim()
                .to_string();
                if !comic.is_empty() {
                    ui::download_series(&dl, &comic);
                }
            }
            "0" => ui::show_settings(),
            _ => {
                println!("Invalid choice. Must be either option 1 or 2.");
                ui::pause("Press Enter to continue...");
            }
        }
    }
}
