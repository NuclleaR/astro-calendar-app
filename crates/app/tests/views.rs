//! T034: the main window (FR-010, FR-011, FR-039, FR-042; data-model.md Calendar.visible,
//! Setting.last_view).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use astro_calendar::daemon_link::{DaemonLink, LinkConfig};
use astro_calendar::views::{CalendarApp, Clock};
use astro_core::ipc::SocketName;
use astro_core::model::{
    AccountKind, EventKind, EventTime, NewAccount, NewCalendar, NewEvent, Provider, ViewKind,
};
use astro_core::store::Store;
use gpui_kit::base::Root;
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode};
use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{
    AppContext, Bounds, Entity, Point, TestAppContext, Window, WindowAppearance, WindowBounds,
    WindowHandle, WindowOptions, px, size,
};
use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

struct Fixture {
    path: PathBuf,
    home: i64,
}

fn unique_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("astro-views-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Two calendars: "Work" with Standup on Thursday 3 December 2026, "Home" with Dentist the same
/// day and an all-day Trip on 10–11 December.
fn fixture() -> Fixture {
    let path = unique_dir().join("astro.db");
    let store = Store::open(&path).unwrap();
    let account = store
        .insert_account(&NewAccount {
            provider: Provider::Microsoft,
            kind: Some(AccountKind::Work),
            remote_user_id: "u".to_owned(),
            email: "u@example.com".to_owned(),
            display_name: "U".to_owned(),
        })
        .unwrap();
    let calendar = |name: &str| NewCalendar {
        remote_id: name.to_owned(),
        name: name.to_owned(),
        provider_color: "#3366cc".to_owned(),
        writable: true,
        default_reminders: None,
    };
    let work = store.upsert_calendar(account, &calendar("Work")).unwrap();
    let home = store.upsert_calendar(account, &calendar("Home")).unwrap();
    let at = |t: &str| EventTime::At(t.parse::<Timestamp>().unwrap());
    let timed = |title: &str, start: &str, end: &str| {
        NewEvent::timed(
            Some(title.to_owned()),
            EventKind::Single,
            title,
            at(start),
            at(end),
        )
    };
    store
        .upsert_event(
            work,
            &timed("Standup", "2026-12-03T09:00:00Z", "2026-12-03T09:30:00Z"),
        )
        .unwrap();
    store
        .upsert_event(
            home,
            &timed("Dentist", "2026-12-03T15:00:00Z", "2026-12-03T16:00:00Z"),
        )
        .unwrap();
    store
        .upsert_event(
            home,
            &NewEvent::all_day(
                Some("Trip".to_owned()),
                EventKind::Single,
                "Trip",
                date(2026, 12, 10),
                date(2026, 12, 12),
            ),
        )
        .unwrap();
    Fixture { path, home }
}

/// A link that never finds a daemon.
fn idle_link() -> (DaemonLink, astro_calendar::daemon_link::LinkEvents) {
    let socket = if cfg!(windows) {
        SocketName::Namespaced(format!("astro-views-none-{}", std::process::id()))
    } else {
        SocketName::File(unique_dir().join("none.sock"))
    };
    DaemonLink::start(LinkConfig {
        socket,
        retry: Duration::from_secs(3600),
        start_daemon: Box::new(|| {}),
    })
}

fn open_app(cx: &mut TestAppContext, path: &Path) -> (WindowHandle<Root>, Entity<CalendarApp>) {
    open_app_after(cx, path, |_| {})
}

/// Opens the app; `setup` runs after the toolkit is initialised and before the window opens.
fn open_app_after(
    cx: &mut TestAppContext,
    path: &Path,
    setup: impl FnOnce(&mut gpui_kit::App),
) -> (WindowHandle<Root>, Entity<CalendarApp>) {
    let store = Store::open(path).unwrap();
    let (link, events) = idle_link();
    let clock = Clock::fixed(TimeZone::UTC, "2026-12-03T08:00:00Z".parse().unwrap());
    cx.update(|cx| {
        gpui_kit::init(cx);
        setup(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1400.), px(1000.)),
        };
        let (window, app) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            |window: &mut Window, cx| {
                cx.new(|cx| CalendarApp::new(store, link, events, clock, window, cx))
            },
        )
        .unwrap();
        (window.downcast::<Root>().unwrap(), app)
    })
}

/// Whether an event with this title is drawn somewhere in the window.
fn shown(window: &Window, title: &str) -> bool {
    window.find_all_by_label(title).iter().any(|e| e.visible())
}

fn view(cx: &mut TestAppContext, app: &Entity<CalendarApp>) -> ViewKind {
    cx.read(|cx| app.read(cx).view())
}

fn anchor(cx: &mut TestAppContext, app: &Entity<CalendarApp>) -> jiff::civil::Date {
    cx.read(|cx| app.read(cx).anchor())
}

#[gpui_kit::test]
fn the_user_switches_between_the_four_views(cx: &mut TestAppContext) {
    let fx = fixture();
    let (window, app) = open_app(cx, &fx.path);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(shown(window, "Standup") && shown(window, "Dentist"));
        assert!(!shown(window, "Trip"), "the trip is next week");

        window.click("view-month", cx);
        assert!(shown(window, "Standup") && shown(window, "Trip"));

        window.click("view-day", cx);
        assert!(shown(window, "Standup") && !shown(window, "Trip"));

        window.click("view-agenda", cx);
        assert!(shown(window, "Standup") && shown(window, "Dentist") && shown(window, "Trip"));
    })
    .unwrap();
    assert_eq!(view(cx, &app), ViewKind::Agenda);
}

#[gpui_kit::test]
fn previous_next_and_today_move_the_period(cx: &mut TestAppContext) {
    let fx = fixture();
    let (window, app) = open_app(cx, &fx.path);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("nav-next", cx);
        assert!(shown(window, "Trip") && !shown(window, "Standup"));
    })
    .unwrap();
    assert_eq!(anchor(cx, &app), date(2026, 12, 10));

    cx.update_window(window.into(), |_, window, cx| {
        window.click("nav-previous", cx);
        window.click("nav-previous", cx);
        assert!(!shown(window, "Standup") && !shown(window, "Trip"));
    })
    .unwrap();
    assert_eq!(anchor(cx, &app), date(2026, 11, 26));

    cx.update_window(window.into(), |_, window, cx| {
        window.click("nav-today", cx);
        assert!(shown(window, "Standup"));
        // FR-039: in the agenda, previous and next move by a month.
        window.click("view-agenda", cx);
        window.click("nav-next", cx);
    })
    .unwrap();
    assert_eq!(anchor(cx, &app), date(2027, 1, 3));
}

#[gpui_kit::test]
fn hiding_a_calendar_hides_its_events_everywhere_and_persists(cx: &mut TestAppContext) {
    let fx = fixture();
    let (window, _app) = open_app(cx, &fx.path);
    let switch = format!("calendar-visible-{}", fx.home);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(shown(window, "Dentist"));
        window.click(switch.clone(), cx);
        assert!(!shown(window, "Dentist"));
        assert!(shown(window, "Standup"), "other calendars stay");
        window.click("view-month", cx);
        assert!(!shown(window, "Dentist") && !shown(window, "Trip"));
        window.click("view-agenda", cx);
        assert!(!shown(window, "Dentist") && !shown(window, "Trip"));
        assert!(shown(window, "Standup"));
    })
    .unwrap();
    let reopened = Store::open(&fx.path).unwrap();
    assert!(!reopened.calendar(fx.home).unwrap().unwrap().visible);
}

#[gpui_kit::test]
fn the_app_opens_in_the_last_view_and_remembers_switches(cx: &mut TestAppContext) {
    let fx = fixture();
    Store::open(&fx.path)
        .unwrap()
        .set_last_view(ViewKind::Month)
        .unwrap();
    let (window, app) = open_app(cx, &fx.path);
    assert_eq!(view(cx, &app), ViewKind::Month);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("view-agenda", cx);
    })
    .unwrap();
    assert_eq!(
        Store::open(&fx.path).unwrap().last_view().unwrap(),
        Some(ViewKind::Agenda)
    );
}

/// T099 (FR-043): the theme follows the system appearance at start. GPUI's test platform has no
/// public way to change the appearance later; that part is checked by hand (quickstart.md).
#[gpui_kit::test]
fn the_theme_follows_the_system_appearance_at_start(cx: &mut TestAppContext) {
    let fx = fixture();
    // Test windows have a light appearance; the theme starts dark.
    let (window, _app) = open_app_after(cx, &fx.path, |cx| {
        Theme::change(ThemeMode::Dark, None, cx);
    });
    cx.run_until_parked();
    let appearance = cx
        .update_window(window.into(), |_, window, _| window.appearance())
        .unwrap();
    assert_eq!(appearance, WindowAppearance::Light);
    assert_eq!(cx.read(|cx| cx.theme().mode), ThemeMode::Light);
}

#[gpui_kit::test]
fn the_first_start_opens_the_week_view(cx: &mut TestAppContext) {
    let fx = fixture();
    let (_window, app) = open_app(cx, &fx.path);
    assert_eq!(view(cx, &app), ViewKind::Week);
}
