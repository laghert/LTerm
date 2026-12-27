pub mod agents;
pub mod ask;
pub mod config;
pub mod extras;
pub mod input;
pub mod renderer;
pub mod terminal;
pub mod themes;
pub mod ui;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;

use crate::config::Config;
use crate::ui::window::{LTermWindow, LaunchOptions};

pub fn run() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    // Wywołanie z hooka Claude Code: bez GTK.
    if std::env::args().nth(1).as_deref() == Some("--claude-hook") {
        ask::run_hook();
        return;
    }

    let (opts, theme_override) = parse_cli_args();

    let mut cfg = Config::load();
    if let Some(t) = theme_override {
        cfg.theme_id = t;
    }
    let config = Rc::new(RefCell::new(cfg));

    let app = gtk4::Application::builder()
        .application_id("dev.lterm.LTerm")
        .flags(gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let opts_rc = Rc::new(RefCell::new(Some(opts)));
    app.connect_startup(|_| ask::start());
    app.connect_shutdown(|_| ask::stop());
    app.connect_activate(move |app| {
        let launch = opts_rc.borrow_mut().take().unwrap_or(LaunchOptions {
            working_dir: None,
            command: None,
            title: None,
            dropdown: false,
        });
        let win = LTermWindow::new(app, config.clone(), launch);
        win.window.present();
    });

    app.run_with_args::<&str>(&[]);
}

fn parse_cli_args() -> (LaunchOptions, Option<String>) {
    let args: Vec<String> = std::env::args().collect();
    let mut working_dir: Option<PathBuf> = None;
    let mut command: Option<Vec<String>> = None;
    let mut title: Option<String> = None;
    let mut theme: Option<String> = None;
    let mut dropdown = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "LTerm (crystal-term) {} - terminal z blokami poleceń (Calcite)\n\n\
                     USAGE:\n  lterm [OPTIONS] [-- COMMAND...]\n  crystal-term [OPTIONS] [-- COMMAND...]\n\n\
                     OPTIONS:\n  -d, --working-directory <DIR>   Start in specified directory\n  \
                     -e, --command <CMD...>          Execute command in terminal\n  \
                     -t, --title <TITLE>             Set initial window title\n  \
                     --theme <THEME_ID>              Override theme (e.g. crystal-dark, catppuccin-mocha)\n  \
                     --dropdown, --quake             Launch in borderless drop-down mode\n  \
                     -h, --help                      Print help\n  \
                     -v, --version                   Print version",
                    env!("CARGO_PKG_VERSION")
                );
                std::process::exit(0);
            }
            "-v" | "--version" => {
                println!("lterm (crystal-term) {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--dropdown" | "--quake" => {
                dropdown = true;
            }
            "-d" | "--working-directory" => {
                if let Some(val) = args.get(i + 1) {
                    working_dir = Some(PathBuf::from(val));
                    i += 1;
                }
            }
            "-t" | "--title" => {
                if let Some(val) = args.get(i + 1) {
                    title = Some(val.clone());
                    i += 1;
                }
            }
            "--theme" => {
                if let Some(val) = args.get(i + 1) {
                    theme = Some(val.clone());
                    i += 1;
                }
            }
            "-e" | "--command" | "--" => {
                if i + 1 < args.len() {
                    command = Some(args[i + 1..].to_vec());
                }
                break;
            }
            _ => {}
        }
        i += 1;
    }

    (
        LaunchOptions {
            working_dir,
            command,
            title,
            dropdown,
        },
        theme,
    )
}
