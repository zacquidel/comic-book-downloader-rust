mod ui;

use comic_book_downloader::downloader::Downloader;
use comic_book_downloader::index::DOWNLOAD_DIR;
use std::fs;
use std::process;

fn main() {
    if let Err(e) = ctrlc::set_handler(|| {
        println!("\n\nExiting...");
        process::exit(0);
    }) {
        eprintln!("Warning: failed to register Ctrl+C handler: {e}");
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
