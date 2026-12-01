//! The tray icon on Linux (FR-022, FR-044, research R17).
//!
//! Own code on the `dbus` crate. The daemon exports `org.kde.StatusNotifierItem` at
//! `/StatusNotifierItem` and a `com.canonical.dbusmenu` menu at `/MenuBar`, and registers with
//! `org.kde.StatusNotifierWatcher`, which Plasma provides. It registers again whenever a watcher
//! appears, so a tray that starts after the daemon (at login, or after a Plasma restart) still
//! gets the icon.

use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use astro_core::APP_NAME;
use astro_core::model::Language;
use dbus::Message;
use dbus::arg::{PropMap, RefArg, Variant};
use dbus::blocking::{BlockingSender, Connection};
use dbus::channel::{MatchingReceiver, Sender as _};
use dbus::message::MatchRule;
use dbus::strings::{ErrorName, Interface, Member, Path};

use crate::lifecycle::TrayAction;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU_INTERFACE: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
/// The item id (an identifier; users see `APP_NAME`).
const APP_ID: &str = "astro-calendar";
/// A name from the freedesktop icon naming spec, so every icon theme has it.
const ICON: &str = "x-office-calendar";
const ROOT_ID: i32 = 0;
const OPEN_ID: i32 = 1;
const QUIT_ID: i32 = 2;
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the tray thread waits for bus messages before it checks for new labels and stop.
const POLL: Duration = Duration::from_millis(100);

/// The texts of the tray menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuLabels {
    pub open_calendar: String,
    pub quit: String,
}

/// The menu texts in the UI language (FR-040, FR-044).
pub fn menu_labels(language: Language) -> MenuLabels {
    let (open_calendar, quit) = match language {
        Language::En => ("Open calendar", "Quit"),
        Language::Uk => ("Відкрити календар", "Вийти"),
    };
    MenuLabels {
        open_calendar: open_calendar.to_owned(),
        quit: quit.to_owned(),
    }
}

/// The language of the operating system (FR-040).
pub fn system_language() -> Language {
    Language::from_locale(sys_locale::get_locale().as_deref())
}

/// Which bus the tray uses.
pub enum Bus {
    /// The user's session bus (`DBUS_SESSION_BUS_ADDRESS`).
    Session,
    /// A bus at this address (tests).
    Address(String),
}

/// The tray icon. Dropping it removes the icon.
pub struct Tray {
    shown: Arc<AtomicBool>,
    labels: Sender<MenuLabels>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

struct Menu {
    labels: MenuLabels,
    revision: u32,
}

type Layout = (i32, PropMap, Vec<Variant<Box<dyn RefArg>>>);

impl Tray {
    /// Exports the item and its menu and registers with the tray, if one is running.
    /// Fails only when the bus cannot be reached.
    pub fn start(
        bus: Bus,
        labels: MenuLabels,
        on_action: impl Fn(TrayAction) + Send + 'static,
    ) -> Result<Tray, dbus::Error> {
        let conn = match bus {
            Bus::Session => Connection::new_session()?,
            Bus::Address(address) => Connection::new_address(&address)?,
        };
        let service = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        conn.request_name(service.as_str(), false, true, true)?;

        let menu = Arc::new(Mutex::new(Menu {
            labels,
            revision: 1,
        }));
        let handler_menu = Arc::clone(&menu);
        conn.start_receive(
            MatchRule::new_method_call(),
            Box::new(move |msg, conn| {
                let reply = handle_call(&msg, &handler_menu, &on_action)
                    .or_else(|| dbus::channel::default_reply(&msg));
                if let Some(reply) = reply {
                    let _ = conn.send(reply);
                }
                true
            }),
        );

        // The tray appears or goes away (Plasma starts, stops or restarts).
        let shown = Arc::new(AtomicBool::new(false));
        let watcher_appeared = Arc::new(AtomicBool::new(false));
        let appeared = Arc::clone(&watcher_appeared);
        let owner_shown = Arc::clone(&shown);
        let rule = MatchRule::new_signal("org.freedesktop.DBus", "NameOwnerChanged")
            .with_sender("org.freedesktop.DBus");
        conn.add_match(
            rule,
            move |(name, _old, new): (String, String, String), _: &Connection, _: &Message| {
                if name == WATCHER {
                    if new.is_empty() {
                        owner_shown.store(false, Ordering::SeqCst);
                    } else {
                        appeared.store(true, Ordering::SeqCst);
                    }
                }
                true
            },
        )?;
        shown.store(register(&conn, &service), Ordering::SeqCst);

        let (labels_tx, labels_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let shown = Arc::clone(&shown);
            let stop = Arc::clone(&stop);
            move || {
                serve(
                    &conn,
                    &service,
                    &menu,
                    &labels_rx,
                    &watcher_appeared,
                    &shown,
                    &stop,
                );
                shown.store(false, Ordering::SeqCst);
            }
        });
        Ok(Tray {
            shown,
            labels: labels_tx,
            stop,
            thread: Some(thread),
        })
    }

    /// Whether the tray shows the icon right now.
    pub fn is_shown(&self) -> bool {
        self.shown.load(Ordering::SeqCst)
    }

    /// The flag behind [`Tray::is_shown`], for the lifetime rules.
    pub fn shown_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shown)
    }

    /// Changes the menu texts (the UI language changed).
    pub fn set_labels(&self, labels: MenuLabels) {
        // The thread only stops together with this handle.
        let _ = self.labels.send(labels);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The tray thread: answers bus calls, re-registers with a new watcher, applies new labels.
fn serve(
    conn: &Connection,
    service: &str,
    menu: &Mutex<Menu>,
    labels: &Receiver<MenuLabels>,
    watcher_appeared: &AtomicBool,
    shown: &AtomicBool,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::SeqCst) {
        if watcher_appeared.swap(false, Ordering::SeqCst) {
            shown.store(register(conn, service), Ordering::SeqCst);
        }
        while let Ok(new_labels) = labels.try_recv() {
            let revision = {
                let mut menu = menu.lock().unwrap_or_else(|e| e.into_inner());
                menu.labels = new_labels;
                menu.revision += 1;
                menu.revision
            };
            let signal = Message::signal(
                &Path::from(MENU_PATH),
                &Interface::from(MENU_INTERFACE),
                &Member::from("LayoutUpdated"),
            )
            .append2(revision, ROOT_ID);
            let _ = conn.send(signal);
        }
        if let Err(e) = conn.process(POLL) {
            eprintln!("astro-daemon: the tray lost the session bus: {e}");
            return;
        }
    }
}

/// Registers the item with the watcher; false when no tray is running.
fn register(conn: &Connection, service: &str) -> bool {
    let mut call =
        Message::new_method_call(WATCHER, WATCHER_PATH, WATCHER, "RegisterStatusNotifierItem")
            .expect("valid names")
            .append1(service);
    // Never start a watcher through bus activation: no tray means no icon.
    call.set_auto_start(false);
    conn.send_with_reply_and_block(call, CALL_TIMEOUT).is_ok()
}

fn variant(value: impl RefArg + 'static) -> Variant<Box<dyn RefArg>> {
    Variant(Box::new(value))
}

fn item_properties() -> PropMap {
    let no_pixmaps = Vec::<(i32, i32, Vec<u8>)>::new;
    let mut props = PropMap::new();
    props.insert("Category".into(), variant("ApplicationStatus".to_owned()));
    props.insert("Id".into(), variant(APP_ID.to_owned()));
    props.insert("Title".into(), variant(APP_NAME.to_owned()));
    props.insert("Status".into(), variant("Active".to_owned()));
    props.insert("WindowId".into(), variant(0i32));
    props.insert("IconName".into(), variant(ICON.to_owned()));
    props.insert("IconPixmap".into(), variant(no_pixmaps()));
    props.insert("OverlayIconName".into(), variant(String::new()));
    props.insert("OverlayIconPixmap".into(), variant(no_pixmaps()));
    props.insert("AttentionIconName".into(), variant(String::new()));
    props.insert("AttentionIconPixmap".into(), variant(no_pixmaps()));
    props.insert("AttentionMovieName".into(), variant(String::new()));
    props.insert(
        "ToolTip".into(),
        variant((
            String::new(),
            no_pixmaps(),
            APP_NAME.to_owned(),
            String::new(),
        )),
    );
    // A click on the icon opens the calendar (`Activate`); the right button opens the menu.
    props.insert("ItemIsMenu".into(), variant(false));
    props.insert("Menu".into(), variant(Path::from(MENU_PATH)));
    props
}

fn menu_properties() -> PropMap {
    let mut props = PropMap::new();
    props.insert("Version".into(), variant(3u32));
    props.insert("TextDirection".into(), variant("ltr".to_owned()));
    props.insert("Status".into(), variant("normal".to_owned()));
    props.insert("IconThemePath".into(), variant(Vec::<String>::new()));
    props
}

/// The properties of one menu entry, or `None` for an unknown id.
fn entry_properties(menu: &Menu, id: i32) -> Option<PropMap> {
    let mut props = PropMap::new();
    match id {
        ROOT_ID => {
            props.insert("children-display".into(), variant("submenu".to_owned()));
        }
        OPEN_ID => {
            props.insert("label".into(), variant(menu.labels.open_calendar.clone()));
        }
        QUIT_ID => {
            props.insert("label".into(), variant(menu.labels.quit.clone()));
        }
        _ => return None,
    }
    Some(props)
}

fn entry_layout(menu: &Menu, id: i32, depth: i32) -> Option<Layout> {
    let props = entry_properties(menu, id)?;
    let children = if id == ROOT_ID && depth != 0 {
        [OPEN_ID, QUIT_ID]
            .into_iter()
            .filter_map(|child| entry_layout(menu, child, depth - 1))
            .map(|layout| variant(layout))
            .collect()
    } else {
        Vec::new()
    };
    Some((id, props, children))
}

fn action_for(id: i32) -> Option<TrayAction> {
    match id {
        OPEN_ID => Some(TrayAction::OpenCalendar),
        QUIT_ID => Some(TrayAction::Quit),
        _ => None,
    }
}

fn error(msg: &Message, name: &str, text: &str) -> Message {
    let text = CString::new(text).expect("no NUL in error texts");
    msg.error(&ErrorName::from(name), &text)
}

fn property_reply(msg: &Message, props: PropMap) -> Message {
    match msg.member().as_deref() {
        Some("GetAll") => msg.method_return().append1(props),
        Some("Get") => {
            let name: String = match msg.read2::<&str, &str>() {
                Ok((_, name)) => name.to_owned(),
                Err(_) => {
                    return error(
                        msg,
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "bad arguments",
                    );
                }
            };
            let mut props = props;
            match props.remove(&name) {
                Some(value) => msg.method_return().append1(value),
                None => error(
                    msg,
                    "org.freedesktop.DBus.Error.UnknownProperty",
                    "no such property",
                ),
            }
        }
        _ => error(
            msg,
            "org.freedesktop.DBus.Error.PropertyReadOnly",
            "the properties are read-only",
        ),
    }
}

/// Answers a call on the item or the menu; `None` leaves it to the default reply.
fn handle_call(
    msg: &Message,
    menu: &Mutex<Menu>,
    on_action: &dyn Fn(TrayAction),
) -> Option<Message> {
    let path = msg.path()?.to_string();
    let interface = msg.interface()?.to_string();
    let member = msg.member()?.to_string();
    let menu = menu.lock().unwrap_or_else(|e| e.into_inner());
    let reply = match (path.as_str(), interface.as_str(), member.as_str()) {
        (ITEM_PATH | MENU_PATH, INTROSPECTABLE, "Introspect") => {
            msg.method_return().append1(introspection(&path))
        }
        (ITEM_PATH, PROPERTIES, _) => property_reply(msg, item_properties()),
        // A click on the icon does what "Open calendar" does (owner, 2026-12-01).
        (ITEM_PATH, ITEM_INTERFACE, "Activate") => {
            on_action(TrayAction::OpenCalendar);
            msg.method_return()
        }
        // The tray shows the `Menu` itself on a right click; the rest needs no action.
        (ITEM_PATH, ITEM_INTERFACE, "SecondaryActivate" | "ContextMenu" | "Scroll") => {
            msg.method_return()
        }
        (MENU_PATH, PROPERTIES, _) => property_reply(msg, menu_properties()),
        (MENU_PATH, MENU_INTERFACE, "GetLayout") => {
            let Ok((parent, depth)) = msg.read2::<i32, i32>() else {
                return Some(error(
                    msg,
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "bad arguments",
                ));
            };
            match entry_layout(&menu, parent, depth) {
                Some(layout) => msg.method_return().append2(menu.revision, layout),
                None => error(
                    msg,
                    "com.canonical.dbusmenu.Error.UnknownId",
                    "no such item",
                ),
            }
        }
        (MENU_PATH, MENU_INTERFACE, "GetGroupProperties") => {
            let ids: Vec<i32> = msg.read1().unwrap_or_default();
            let ids = if ids.is_empty() {
                vec![ROOT_ID, OPEN_ID, QUIT_ID]
            } else {
                ids
            };
            let entries: Vec<(i32, PropMap)> = ids
                .into_iter()
                .filter_map(|id| entry_properties(&menu, id).map(|props| (id, props)))
                .collect();
            msg.method_return().append1(entries)
        }
        (MENU_PATH, MENU_INTERFACE, "GetProperty") => {
            let Ok((id, name)) = msg.read2::<i32, &str>() else {
                return Some(error(
                    msg,
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "bad arguments",
                ));
            };
            match entry_properties(&menu, id).and_then(|mut props| props.remove(name)) {
                Some(value) => msg.method_return().append1(value),
                None => error(
                    msg,
                    "com.canonical.dbusmenu.Error.UnknownId",
                    "no such item",
                ),
            }
        }
        (MENU_PATH, MENU_INTERFACE, "Event") => {
            if let Ok((id, event)) = msg.read2::<i32, &str>()
                && event == "clicked"
                && let Some(action) = action_for(id)
            {
                on_action(action);
            }
            msg.method_return()
        }
        (MENU_PATH, MENU_INTERFACE, "EventGroup") => {
            type Event = (i32, String, Variant<Box<dyn RefArg>>, u32);
            let events: Vec<Event> = msg.read1().unwrap_or_default();
            for (id, event, _, _) in events {
                if event == "clicked"
                    && let Some(action) = action_for(id)
                {
                    on_action(action);
                }
            }
            msg.method_return().append1(Vec::<i32>::new())
        }
        (MENU_PATH, MENU_INTERFACE, "AboutToShow") => msg.method_return().append1(false),
        (MENU_PATH, MENU_INTERFACE, "AboutToShowGroup") => msg
            .method_return()
            .append2(Vec::<i32>::new(), Vec::<i32>::new()),
        _ => return None,
    };
    Some(reply)
}

fn introspection(path: &str) -> String {
    let interface = if path == ITEM_PATH {
        r#"<interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="i" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="OverlayIconName" type="s" access="read"/>
    <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionMovieName" type="s" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
    <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
    <signal name="NewTitle"/>
    <signal name="NewIcon"/>
    <signal name="NewAttentionIcon"/>
    <signal name="NewOverlayIcon"/>
    <signal name="NewToolTip"/>
    <signal name="NewStatus"><arg name="status" type="s"/></signal>
  </interface>"#
    } else {
        r#"<interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>
    <method name="GetLayout"><arg type="i" name="parentId" direction="in"/><arg type="i" name="recursionDepth" direction="in"/><arg type="as" name="propertyNames" direction="in"/><arg type="u" name="revision" direction="out"/><arg type="(ia{sv}av)" name="layout" direction="out"/></method>
    <method name="GetGroupProperties"><arg type="ai" name="ids" direction="in"/><arg type="as" name="propertyNames" direction="in"/><arg type="a(ia{sv})" name="properties" direction="out"/></method>
    <method name="GetProperty"><arg type="i" name="id" direction="in"/><arg type="s" name="name" direction="in"/><arg type="v" name="value" direction="out"/></method>
    <method name="Event"><arg type="i" name="id" direction="in"/><arg type="s" name="eventId" direction="in"/><arg type="v" name="data" direction="in"/><arg type="u" name="timestamp" direction="in"/></method>
    <method name="EventGroup"><arg type="a(isvu)" name="events" direction="in"/><arg type="ai" name="idErrors" direction="out"/></method>
    <method name="AboutToShow"><arg type="i" name="id" direction="in"/><arg type="b" name="needUpdate" direction="out"/></method>
    <method name="AboutToShowGroup"><arg type="ai" name="ids" direction="in"/><arg type="ai" name="updatesNeeded" direction="out"/><arg type="ai" name="idErrors" direction="out"/></method>
    <signal name="ItemsPropertiesUpdated"><arg type="a(ia{sv})" name="updatedProps"/><arg type="a(ias)" name="removedProps"/></signal>
    <signal name="LayoutUpdated"><arg type="u" name="revision"/><arg type="i" name="parent"/></signal>
    <signal name="ItemActivationRequested"><arg type="i" name="id"/><arg type="u" name="timestamp"/></signal>
  </interface>"#
    };
    format!(
        r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
  </interface>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="Get"><arg name="interface" type="s" direction="in"/><arg name="name" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
    <method name="GetAll"><arg name="interface" type="s" direction="in"/><arg name="values" type="a{{sv}}" direction="out"/></method>
  </interface>
  {interface}
</node>"#
    )
}
