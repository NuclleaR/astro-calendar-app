//! Astro Calendar: the GPUI desktop app (plan.md).

use std::process::ExitCode;
use std::time::Duration;

use astro_calendar::daemon_link::{DaemonLink, DaemonStarter, LinkConfig, daemon_path};
use astro_calendar::views::{CalendarApp, Clock, quit_with_last_window};
use astro_core::ipc::socket_name;
use astro_core::paths;
use astro_core::store::Store;
use gpui_kit::{App, AppContext, TitlebarOptions, WindowOptions};

/// The Wayland/X11 application id; it names the `.desktop` file, not the app.
const APP_ID: &str = "astro-calendar";

type BoxError = Box<dyn std::error::Error>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("astro-calendar: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), BoxError> {
    let data_dir = paths::data_dir().ok_or("cannot find the user data directory")?;
    let store = Store::open(&paths::database_path(&data_dir))?;
    let mut starter = DaemonStarter::new(daemon_path(&std::env::current_exe()?));
    let (link, events) = DaemonLink::start(LinkConfig {
        socket: socket_name(&data_dir)?,
        retry: Duration::from_secs(1),
        start_daemon: Box::new(move || starter.start()),
    });

    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    app.run(move |cx: &mut App| {
        gpui_kit::init(cx);
        // The window process ends with its window; the daemon keeps the tray (FR-044).
        quit_with_last_window(cx, |cx| cx.quit());
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(astro_core::APP_NAME.into()),
                ..Default::default()
            }),
            app_id: Some(APP_ID.to_owned()),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| CalendarApp::new(store, link, events, Clock::system(), window, cx))
        });
        if let Err(e) = opened {
            eprintln!("astro-calendar: cannot open the main window: {e}");
            cx.quit();
        }
    });
    Ok(())
}
