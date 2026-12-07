//! app-launcher — freedesktop application launcher for SigmaOS.
//!
//! Usage:
//!   app-launcher list [filter]           List installed applications
//!   app-launcher search <query>          Fuzzy-search apps (ranked)
//!   app-launcher run <id|name> [file] [url]
//!                                        Launch an application
//!   app-launcher dirs                    Show scanned applications dirs
//!
//! Scans $XDG_DATA_HOME/applications then $XDG_DATA_DIRS/applications,
//! honoring Hidden/NoDisplay/OnlyShowIn/NotShowIn.

use sigmaos_app_launcher::desktop;
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!(
        "usage: app-launcher list [filter] | search <query> | run <id|name> [file] [url] | dirs"
    );
    std::process::exit(2);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };
    let apps = desktop::scan();

    match cmd.as_str() {
        "dirs" => {
            for d in desktop::applications_dirs() {
                println!("{}", d.display());
            }
            ExitCode::SUCCESS
        }
        "list" => {
            let filter = args.get(1).map(|s| s.to_lowercase());
            let mut n = 0;
            for a in &apps {
                if let Some(f) = &filter {
                    if !a.name.to_lowercase().contains(f) && !a.id.to_lowercase().contains(f) {
                        continue;
                    }
                }
                println!("{}\t{}\t{}", a.id, a.name, a.exec);
                n += 1;
            }
            eprintln!("# {n} applications");
            ExitCode::SUCCESS
        }
        "search" => {
            let Some(q) = args.get(1) else { usage() };
            let hits = desktop::search(&apps, q);
            for (a, score) in hits.iter().take(20) {
                println!("{score:>5}\t{}\t{}", a.name, a.id);
            }
            ExitCode::SUCCESS
        }
        "run" => {
            let Some(key) = args.get(1) else { usage() };
            let file = args.get(2).map(String::as_str);
            let url = args.get(3).map(String::as_str);
            match desktop::find_app(&apps, key) {
                Some(app) => match desktop::launch(app, file, url) {
                    Ok(()) => {
                        println!("launched {}", app.name);
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("app-launcher: {e}");
                        ExitCode::FAILURE
                    }
                },
                None => {
                    // try fuzzy best match
                    let hits = desktop::search(&apps, key);
                    if let Some((app, _)) = hits.first() {
                        match desktop::launch(app, file, url) {
                            Ok(()) => {
                                println!("launched {} (best match for '{key}')", app.name);
                                ExitCode::SUCCESS
                            }
                            Err(e) => {
                                eprintln!("app-launcher: {e}");
                                ExitCode::FAILURE
                            }
                        }
                    } else {
                        eprintln!("app-launcher: no application matches '{key}'");
                        ExitCode::FAILURE
                    }
                }
            }
        }
        _ => usage(),
    }
}
