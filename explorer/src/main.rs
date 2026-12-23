use binc_explorer::app::{init, open_window, show};
use binc_explorer::icons::Icons;
use binc_explorer::places::Place;
use binc_explorer::services::Services;
use gpui::App;
use std::process::exit;

const HELP: &str = "Usage: binc-explorer [FILE OR ADDRESS]...

Shows and edits binc documents, in files or on servers (binc://host/name.binc).";

fn main() {
    env_logger::init();
    let mut places = vec![];
    for argument in std::env::args().skip(1) {
        if argument == "--help" || argument == "-h" {
            println!("{HELP}");
            return;
        }
        // Here a name alone is that of a file, as in other programs
        let place = match argument.contains("://") {
            true => Place::parse(&argument),
            false => std::path::absolute(&argument)
                .map(Place::Local)
                .map_err(Into::into),
        };
        match place {
            Ok(place) if !argument.starts_with('-') => places.push(place),
            Ok(_) => fail(HELP),
            Err(e) => fail(&format!("{argument}: {e}")),
        }
    }
    gpui_platform::application()
        .with_assets(Icons)
        .run(move |cx: &mut App| {
            init(Services::of_user(), cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            if places.is_empty() {
                open_window(cx, |_, _| {});
            }
            for place in places {
                show(place, None, cx);
            }
            cx.activate(true);
        });
}

fn fail(message: &str) -> ! {
    eprintln!("{message}");
    exit(1)
}
