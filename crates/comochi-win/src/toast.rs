//! Messages to the person as Windows notifications. They look like every other
//! notification, follow the person's text size and contrast, are read by
//! screen readers, can be muted, and stay in the notification centre (Win+N).
//!
//! An unpackaged program needs an identity for Windows to show its
//! notifications, and a COM class Windows calls when a button is pressed. Both
//! are registered for the current user only (no administrator), pointing at the
//! running daemon; a daemon with its own data folder (tests) registers its own
//! and removes it when it stops.
//!
//! Questions, "I need your help" and "only you can do this" use the reminder
//! style, which stays on screen until answered. Progress updates one
//! notification in place.
//!
//! Ctrl+Alt+Space stops the assistant from the keyboard at any time.

use comochi_core::notify::{Kind, Notice, Reply};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::core::{implement, IUnknown, Interface, Ref, BOOL, GUID, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_POINTER};
use windows::Win32::System::Com::{
    CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject, IClassFactory, IClassFactory_Impl,
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_SPACE,
};
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl,
    NOTIFICATION_USER_INPUT_DATA,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY,
    QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY};
use windows::UI::Notifications::{
    NotificationData, NotificationSetting, NotificationUpdateResult, ToastDismissalReason,
    ToastDismissedEventArgs, ToastNotification, ToastNotificationManager,
};

/// The keyboard shortcut that stops the assistant, as the docs name it.
pub const SHORTCUT: &str = "Ctrl+Alt+Space";
/// The notification of the shortcut itself; the engine's start at 1.
const STOPPED_BY_KEY: u64 = 0;
const GROUP: &str = "comochi";
const HOTKEY: i32 = 1;
/// "What's this?": asks the agent about the control under the pointer.
const ASK_KEY: i32 = 2;
pub const ASK_SHORTCUT: &str = "Ctrl+Alt+H";
/// The notification saying a question went to the agent.
const ASKED_NOTICE: u64 = u64::MAX - 1;
static ASKED: Mutex<Vec<(i32, i32)>> = Mutex::new(Vec::new());

/// Points the person asked about with the "what's this?" key since the last call.
pub fn questions() -> Vec<(i32, i32)> {
    ASKED
        .lock()
        .map(|mut a| std::mem::take(&mut *a))
        .unwrap_or_default()
}
/// The class Windows calls for the everyday data folder.
const MAIN_CLASS: GUID = GUID::from_u128(0x5c0a_3e0e_7d1f_4b7c_9a51_2f6b_c0d3_a11d);

/// Who CoMochi is to Windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub app: String,
    pub class: GUID,
    pub name: String,
    /// Registered only while this daemon runs.
    temporary: bool,
}

/// The identity for a data folder: the everyday one, or one of its own for
/// any other folder (tests, the separate desktop).
pub fn identity(home: &Path) -> Identity {
    let everyday = comochi_proto::paths::default_home().is_some_and(|d| same(&d, home));
    if everyday {
        return Identity {
            app: "CoMochi".into(),
            class: MAIN_CLASS,
            name: "CoMochi".into(),
            temporary: false,
        };
    }
    // FNV-1a of the folder, stable between runs.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let folder = home.to_string_lossy().trim_end_matches('\\').to_lowercase();
    for b in folder.bytes() {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    Identity {
        app: format!("CoMochi.{hash:016x}"),
        class: GUID::from_u128(MAIN_CLASS.to_u128() ^ u128::from(hash)),
        name: "CoMochi (test)".into(),
        temporary: true,
    }
}

fn same(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

enum Order {
    Show(Notice),
    Dismiss(u64),
    /// The person tapped the message, not a button, of one that waits.
    Reopen(u64),
}

struct Shared {
    orders: Mutex<Sender<Order>>,
    identity: Identity,
}

static SHARED: OnceLock<Shared> = OnceLock::new();
static REPLIES: Mutex<Vec<(u64, Reply)>> = Mutex::new(Vec::new());
/// What each shown notification's buttons mean, by id: the options of a question.
static OPTIONS: Mutex<Option<HashMap<u64, Vec<String>>>> = Mutex::new(None);
/// Notifications up that wait for something; taken down when the daemon
/// stops, as nobody would act on them. Others stay in the notification centre.
static WAITING: Mutex<Vec<u64>> = Mutex::new(Vec::new());

fn push(id: u64, reply: Reply) {
    if let Ok(mut waiting) = WAITING.lock() {
        waiting.retain(|w| *w != id);
    }
    if let Ok(mut replies) = REPLIES.lock() {
        replies.push((id, reply));
    }
}

/// Ids start again at 1 in each run; tags must not, or a new notification
/// would replace an old one in the notification centre.
fn tag(id: u64) -> HSTRING {
    static RUN: OnceLock<u32> = OnceLock::new();
    let run = RUN.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_micros() as u32)
    });
    HSTRING::from(format!("{run:08x}-{id}"))
}

/// Registers CoMochi with Windows for this data folder and starts the
/// notification thread. Call once, from the daemon.
pub fn start(home: &Path) {
    let identity = identity(home);
    SHARED.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let thread_identity = identity.clone();
        let icon = home.join("comochi.png");
        std::thread::spawn(move || run(rx, thread_identity, icon));
        Shared {
            orders: Mutex::new(tx),
            identity,
        }
    });
}

fn send(order: Order) -> Result<(), String> {
    let shared = SHARED.get().ok_or("notifications are not started")?;
    shared
        .orders
        .lock()
        .map_err(|_| "notifications stopped")?
        .send(order)
        .map_err(|_| "notifications stopped".to_string())
}

/// The identity in use, once started.
pub fn current() -> Option<Identity> {
    SHARED.get().map(|s| s.identity.clone())
}

/// Shows or updates a notification. Fails when the person has turned
/// CoMochi's notifications off, so the agent does not wait for an answer.
pub fn show(notice: &Notice) -> Result<(), String> {
    let shared = SHARED.get().ok_or("notifications are not started")?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
        shared.identity.app.as_str(),
    ))
    .map_err(|e| format!("Windows notifications are not available: {}", e.message()))?;
    match notifier.Setting() {
        Ok(NotificationSetting::Enabled) | Err(_) => {}
        Ok(_) => {
            return Err(
                "muted: the user has turned off CoMochi's notifications in Windows \
                        settings; they will not see this. Tell them another way, or carry on"
                    .into(),
            )
        }
    }
    send(Order::Show(notice.clone()))
}

pub fn dismiss(id: u64) {
    let _ = send(Order::Dismiss(id));
}

/// What the person pressed since the last call.
pub fn replies() -> Vec<(u64, Reply)> {
    REPLIES
        .lock()
        .map(|mut r| std::mem::take(&mut *r))
        .unwrap_or_default()
}

/// Why a notification may not pop up now, if Windows is holding them back.
pub fn quiet() -> Option<&'static str> {
    let state = unsafe { SHQueryUserNotificationState() }.ok()?;
    match state {
        QUNS_ACCEPTS_NOTIFICATIONS | QUNS_APP => None,
        QUNS_QUIET_TIME => Some("Windows is in do not disturb"),
        QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN => Some("a full-screen app is in front"),
        QUNS_PRESENTATION_MODE => Some("Windows is in presentation mode"),
        _ => Some("the computer is locked or nobody is at it"),
    }
}

/// Removes this daemon's registration, if it was only for its run.
pub fn stop() {
    let Some(shared) = SHARED.get() else {
        return;
    };
    let app = HSTRING::from(shared.identity.app.as_str());
    let group = HSTRING::from(GROUP);
    if let Ok(history) = ToastNotificationManager::History() {
        if shared.identity.temporary {
            let _ = history.RemoveGroupWithId(&group, &app);
        } else {
            let waiting = WAITING.lock().map(|w| w.clone()).unwrap_or_default();
            for id in waiting {
                let _ = history.RemoveGroupedTagWithId(&tag(id), &group, &app);
            }
        }
    }
    if shared.identity.temporary {
        unregister(&shared.identity);
    }
}

/// Takes down notifications with buttons left by a daemon that did not stop
/// cleanly: their answers would reach nobody.
fn clear_leftovers(app: &HSTRING) -> windows::core::Result<()> {
    let history = ToastNotificationManager::History()?;
    let old = history.GetHistoryWithId(app)?;
    for i in 0..old.Size()? {
        let toast = old.GetAt(i)?;
        if toast.Content()?.GetXml()?.to_string().contains("<actions") {
            history.RemoveGroupedTagWithId(&toast.Tag()?, &toast.Group()?, app)?;
        }
    }
    Ok(())
}

// ---- Registration -------------------------------------------------------------

fn key(path: &str) -> Option<HKEY> {
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    }
    .ok()
    .ok()?;
    Some(key)
}

fn set(key: HKEY, name: Option<&str>, value: &str) {
    let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
    let name = name.map(HSTRING::from);
    unsafe {
        let _ = RegSetValueExW(
            key,
            name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())),
            None,
            REG_SZ,
            Some(bytes),
        );
    }
}

fn class_path(identity: &Identity) -> String {
    format!("Software\\Classes\\CLSID\\{{{:?}}}", identity.class)
}

fn register(identity: &Identity, icon: &Path) -> Result<(), String> {
    let app = key(&format!(
        "Software\\Classes\\AppUserModelId\\{}",
        identity.app
    ))
    .ok_or("could not register CoMochi's notifications")?;
    set(app, Some("DisplayName"), &identity.name);
    set(app, Some("IconUri"), &icon.to_string_lossy());
    set(app, Some("IconBackgroundColor"), "FFF4ECE6");
    set(
        app,
        Some("CustomActivator"),
        &format!("{{{:?}}}", identity.class),
    );
    if identity.temporary {
        // Only a running daemon answers; Windows must never start one for a
        // test's folder. The owner lets a later daemon tidy up after a crash.
        set(app, Some("CoMochiOwner"), &std::process::id().to_string());
        return Ok(());
    }
    // When a button is pressed while no daemon runs, Windows starts one.
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let server = key(&format!("{}\\LocalServer32", class_path(identity)))
        .ok_or("could not register CoMochi's notifications")?;
    set(server, None, &format!("\"{}\"", exe.display()));
    Ok(())
}

/// Removes temporary registrations whose daemon is gone.
fn sweep() {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, KEY_READ, RRF_RT_REG_SZ,
    };
    let root = HSTRING::from("Software\\Classes\\AppUserModelId");
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &root, None, KEY_READ, &mut key) }.is_err() {
        return;
    }
    let mut names = Vec::new();
    for i in 0.. {
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        let found = unsafe {
            RegEnumKeyExW(
                key,
                i,
                Some(windows::core::PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if found.is_err() {
            break;
        }
        names.push(String::from_utf16_lossy(&name[..length as usize]));
    }
    let value = |sub: &str, name: &str| -> Option<String> {
        let mut text = [0u16; 128];
        let mut size = (text.len() * 2) as u32;
        unsafe {
            RegGetValueW(
                key,
                &HSTRING::from(sub),
                &HSTRING::from(name),
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        Some(String::from_utf16_lossy(&text[..end]))
    };
    for name in names.iter().filter(|n| n.starts_with("CoMochi.")) {
        // Without an owner it predates owners, so it is stale too.
        let owner = value(name, "CoMochiOwner").and_then(|p| p.parse::<u32>().ok());
        let alive = owner.is_some_and(|owner| {
            crate::process::exe_name(owner).is_some_and(|e| e.eq_ignore_ascii_case("mochid.exe"))
        });
        if alive {
            continue;
        }
        let class = value(name, "CustomActivator").unwrap_or_default();
        unsafe {
            let _ = RegDeleteTreeW(key, &HSTRING::from(name.as_str()));
            if class.starts_with('{') {
                let _ = RegDeleteTreeW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(format!("Software\\Classes\\CLSID\\{class}")),
                );
            }
        }
    }
    unsafe {
        let _ = RegCloseKey(key);
    }
}

fn unregister(identity: &Identity) {
    unsafe {
        let _ = RegDeleteTreeW(
            HKEY_CURRENT_USER,
            &HSTRING::from(format!(
                "Software\\Classes\\AppUserModelId\\{}",
                identity.app
            )),
        );
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(class_path(identity)));
    }
}

/// The mochi of the tray, as the notifications' picture.
fn write_icon(path: &PathBuf) {
    if path.exists() {
        return;
    }
    const SIZE: u32 = 64;
    let inside = |x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32| {
        ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
    };
    let image = image::RgbaImage::from_fn(SIZE, SIZE, |px, py| {
        let mut sum = [0u32; 4];
        for s in 0..16 {
            let x = (px as f32 + (s % 4) as f32 / 4.0 + 0.125) / SIZE as f32;
            let y = (py as f32 + (s / 4) as f32 / 4.0 + 0.125) / SIZE as f32;
            if inside(x, y, 0.5, 0.56, 0.47, 0.40) && y < 0.90 {
                let eye =
                    inside(x, y, 0.36, 0.55, 0.05, 0.07) || inside(x, y, 0.64, 0.55, 0.05, 0.07);
                let c = if eye { [60, 42, 48] } else { [250, 244, 236] };
                for i in 0..3 {
                    sum[i] += c[i];
                }
                sum[3] += 255;
            }
        }
        let covered = sum[3] / 255;
        let rgb = |i: usize| sum[i].checked_div(covered).unwrap_or(0) as u8;
        image::Rgba([rgb(0), rgb(1), rgb(2), (sum[3] / 16) as u8])
    });
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = image.save_with_format(path, image::ImageFormat::Png);
}

// ---- Button presses -------------------------------------------------------------

#[implement(INotificationActivationCallback)]
struct Activator;

impl INotificationActivationCallback_Impl for Activator_Impl {
    fn Activate(
        &self,
        _app: &PCWSTR,
        arguments: &PCWSTR,
        _data: *const NOTIFICATION_USER_INPUT_DATA,
        _count: u32,
    ) -> windows::core::Result<()> {
        let arguments = unsafe { arguments.to_string() }.unwrap_or_default();
        if let Some((id, reply)) = parse_arguments(&arguments) {
            push(id, reply);
        } else if let Some(id) = opened(&arguments) {
            let _ = send(Order::Reopen(id));
        }
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut core::ffi::c_void,
    ) -> windows::core::Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let callback: INotificationActivationCallback = Activator.into();
        unsafe { callback.query(iid, object) }.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

/// The id of a notification whose message, not a button, was tapped.
fn opened(arguments: &str) -> Option<u64> {
    let mut id = None;
    let mut open = false;
    for pair in arguments.split('&') {
        match pair.split_once('=') {
            Some(("id", v)) => id = v.parse::<u64>().ok(),
            Some(("do", "open")) => open = true,
            _ => {}
        }
    }
    id.filter(|_| open)
}

/// `id=3&do=answer&n=1` into what the person did. Pressing the notification
/// itself, rather than a button, answers nothing.
fn parse_arguments(arguments: &str) -> Option<(u64, Reply)> {
    let mut id = None;
    let mut action = None;
    let mut option = None;
    for pair in arguments.split('&') {
        match pair.split_once('=') {
            Some(("id", v)) => id = v.parse::<u64>().ok(),
            Some(("do", v)) => action = Some(v),
            Some(("n", v)) => option = v.parse::<usize>().ok(),
            _ => {}
        }
    }
    let id = id?;
    let reply = match action? {
        "stop" => Reply::Stop,
        "ok" => Reply::Dismissed,
        "answer" => {
            let options = OPTIONS.lock().ok()?;
            let chosen = options.as_ref()?.get(&id)?.get(option?)?.clone();
            Reply::Chose(chosen)
        }
        _ => return None,
    };
    Some((id, reply))
}

// ---- Content ----------------------------------------------------------------------

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn action(label: &str, arguments: &str) -> String {
    format!(
        "<action content=\"{}\" arguments=\"{}\" activationType=\"foreground\"/>",
        escape(label),
        escape(arguments)
    )
}

/// The notification's XML. Progress text and value are bound, so they can be
/// updated in place.
fn content(notice: &Notice) -> String {
    let id = notice.id;
    let title = if id == STOPPED_BY_KEY {
        "Your assistant has stopped"
    } else {
        notice.kind.title()
    };
    let mut actions = String::new();
    match notice.kind {
        Kind::Ask => {
            for (n, option) in notice.options.iter().enumerate() {
                actions.push_str(&action(option, &format!("id={id}&do=answer&n={n}")));
            }
        }
        Kind::Progress => {
            actions.push_str(&action("Stop the assistant", &format!("id={id}&do=stop")))
        }
        Kind::Stuck => {
            actions.push_str(&action("OK", &format!("id={id}&do=ok")));
            actions.push_str(&action("Stop the assistant", &format!("id={id}&do=stop")));
        }
        Kind::Attention => actions.push_str(&action("OK", &format!("id={id}&do=ok"))),
        Kind::Info | Kind::Done => {}
    }
    let body = if notice.kind == Kind::Progress {
        "{body}".to_string()
    } else {
        escape(&notice.text)
    };
    let progress = if notice.kind == Kind::Progress {
        "<progress value=\"{value}\" valueStringOverride=\"{label}\" status=\"{status}\"/>"
    } else {
        ""
    };
    // Reminders stay on screen until answered; Windows asks for a button.
    let scenario = if notice.kind.stays() && notice.kind != Kind::Progress {
        " scenario=\"reminder\""
    } else {
        ""
    };
    let audio = if notice.sound {
        ""
    } else {
        "<audio silent=\"true\"/>"
    };
    let actions = if actions.is_empty() {
        String::new()
    } else {
        format!("<actions>{actions}</actions>")
    };
    format!(
        "<toast launch=\"id={id}&amp;do=open\"{scenario}><visual><binding template=\"ToastGeneric\">\
         <text>{}</text><text>{body}</text>{progress}</binding></visual>{actions}{audio}</toast>",
        escape(title)
    )
}

fn data(notice: &Notice, sequence: u32) -> windows::core::Result<NotificationData> {
    let data = NotificationData::new()?;
    let values = data.Values()?;
    let (value, label) = match notice.percent {
        Some(p) => (format!("{:.2}", f64::from(p) / 100.0), format!("{p}%")),
        None => ("indeterminate".to_string(), String::new()),
    };
    values.Insert(&HSTRING::from("body"), &HSTRING::from(notice.text.as_str()))?;
    values.Insert(&HSTRING::from("value"), &HSTRING::from(value))?;
    values.Insert(&HSTRING::from("label"), &HSTRING::from(label))?;
    values.Insert(&HSTRING::from("status"), &HSTRING::from(""))?;
    data.SetSequenceNumber(sequence)?;
    Ok(data)
}

// ---- The thread -------------------------------------------------------------------

struct Shown {
    /// Kept, so its Dismissed handler stays connected.
    _toast: ToastNotification,
    notice: Notice,
}

fn display(
    notice: &Notice,
    identity: &Identity,
    shown: &mut HashMap<u64, Shown>,
    sequence: &mut u32,
) -> windows::core::Result<()> {
    let app = HSTRING::from(identity.app.as_str());
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&app)?;
    let tag = tag(notice.id);
    let group = HSTRING::from(GROUP);
    if let Ok(mut options) = OPTIONS.lock() {
        options
            .get_or_insert_with(HashMap::new)
            .insert(notice.id, notice.options.clone());
    }
    *sequence += 1;
    // Progress already up: update it in place, without popping up again.
    if notice.kind == Kind::Progress
        && shown
            .get(&notice.id)
            .is_some_and(|s| s.notice.kind == Kind::Progress)
    {
        let result = notifier.UpdateWithTagAndGroup(&data(notice, *sequence)?, &tag, &group)?;
        if result == NotificationUpdateResult::Succeeded {
            return Ok(());
        }
    }
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(content(notice)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.SetTag(&tag)?;
    toast.SetGroup(&group)?;
    if notice.kind == Kind::Progress {
        toast.SetData(&data(notice, *sequence)?)?;
    }
    let id = notice.id;
    let kind = notice.kind;
    toast.Dismissed(&TypedEventHandler::new(
        move |_, args: Ref<ToastDismissedEventArgs>| {
            // Closed by the person; not timed out into the notification centre.
            if args.ok()?.Reason()? == ToastDismissalReason::UserCanceled && kind.stays() {
                push(id, Reply::Dismissed);
            }
            Ok(())
        },
    ))?;
    notifier.Show(&toast)?;
    if kind.stays() {
        if let Ok(mut waiting) = WAITING.lock() {
            if !waiting.contains(&id) {
                waiting.push(id);
            }
        }
    }
    shown.insert(
        id,
        Shown {
            _toast: toast,
            notice: notice.clone(),
        },
    );
    Ok(())
}

fn run(orders: Receiver<Order>, identity: Identity, icon: PathBuf) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    write_icon(&icon);
    sweep();
    if let Err(e) = register(&identity, &icon) {
        eprintln!("comochi: {e}");
    }
    let factory: IClassFactory = Factory.into();
    let cookie = unsafe {
        CoRegisterClassObject(
            &identity.class,
            &factory,
            CLSCTX_LOCAL_SERVER,
            REGCLS_MULTIPLEUSE,
        )
    };
    if let Err(e) = &cookie {
        eprintln!("comochi: buttons on notifications will not answer: {e}");
    }
    // The shortcuts belong to the everyday daemon: a test daemon holding
    // them would leave the real one without its stop key.
    let shortcuts = !identity.temporary;
    let shortcut = if !shortcuts {
        Ok(())
    } else {
        unsafe {
            RegisterHotKey(
                None,
                HOTKEY,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                u32::from(VK_SPACE.0),
            )
        }
    };
    if let Err(e) = shortcut {
        eprintln!("comochi: {SHORTCUT} is taken by another program: {e}");
    }
    let ask = if !shortcuts {
        Ok(())
    } else {
        unsafe {
            RegisterHotKey(
                None,
                ASK_KEY,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                u32::from(b'H'),
            )
        }
    };
    if let Err(e) = ask {
        eprintln!("comochi: {ASK_SHORTCUT} is taken by another program: {e}");
    }
    let app = HSTRING::from(identity.app.as_str());
    if let Err(e) = clear_leftovers(&app) {
        eprintln!("comochi: could not tidy old notifications: {}", e.message());
    }
    let group = HSTRING::from(GROUP);
    let mut shown: HashMap<u64, Shown> = HashMap::new();
    let mut sequence = 0;
    loop {
        match orders.recv_timeout(Duration::from_millis(50)) {
            Ok(Order::Show(notice)) => {
                if let Err(e) = display(&notice, &identity, &mut shown, &mut sequence) {
                    eprintln!("comochi: could not show a notification: {}", e.message());
                }
            }
            Ok(Order::Dismiss(id)) => {
                shown.remove(&id);
                if let Ok(mut waiting) = WAITING.lock() {
                    waiting.retain(|w| *w != id);
                }
                if let Ok(history) = ToastNotificationManager::History() {
                    let _ = history.RemoveGroupedTagWithId(&tag(id), &group, &app);
                }
            }
            Ok(Order::Reopen(id)) => {
                // Tapping a question takes it away without an answer: bring
                // it back, so its buttons are there to press.
                let again = shown.get(&id).map(|s| s.notice.clone()).filter(|n| {
                    matches!(n.kind, Kind::Ask | Kind::Stuck | Kind::Attention)
                        && WAITING.lock().is_ok_and(|w| w.contains(&n.id))
                });
                if let Some(mut notice) = again {
                    notice.sound = false;
                    if let Err(e) = display(&notice, &identity, &mut shown, &mut sequence) {
                        eprintln!("comochi: could not show a notification: {}", e.message());
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_HOTKEY && message.wParam.0 == HOTKEY as usize {
                stop_by_key(&identity, &mut shown, &mut sequence);
            }
            if message.message == WM_HOTKEY && message.wParam.0 == ASK_KEY as usize {
                ask_by_key(&identity, &mut shown, &mut sequence);
            }
        }
    }
    if let Ok(cookie) = cookie {
        unsafe {
            let _ = CoRevokeClassObject(cookie);
        }
    }
}

/// "What's this?": remember where the pointer is for the agent, and say so.
fn ask_by_key(identity: &Identity, shown: &mut HashMap<u64, Shown>, sequence: &mut u32) {
    let mut at = windows::Win32::Foundation::POINT::default();
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut at) };
    if let Ok(mut asked) = ASKED.lock() {
        asked.push((at.x, at.y));
    }
    let notice = Notice {
        id: ASKED_NOTICE,
        kind: Kind::Info,
        text: "I have asked your assistant what this is. It will explain next time it is working."
            .into(),
        percent: None,
        options: Vec::new(),
        sound: true,
        speak: false,
    };
    let _ = display(&notice, identity, shown, sequence);
}

/// The shortcut: stop the assistant, and say so.
fn stop_by_key(identity: &Identity, shown: &mut HashMap<u64, Shown>, sequence: &mut u32) {
    push(STOPPED_BY_KEY, Reply::Stop);
    let notice = Notice {
        id: STOPPED_BY_KEY,
        kind: Kind::Info,
        text: "It will wait until you let it carry on.".into(),
        percent: None,
        options: Vec::new(),
        sound: true,
        speak: false,
    };
    let _ = display(&notice, identity, shown, sequence);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(kind: Kind, text: &str, options: &[&str]) -> Notice {
        Notice {
            id: 4,
            kind,
            text: text.into(),
            percent: Some(40),
            options: options.iter().map(|o| o.to_string()).collect(),
            sound: true,
            speak: false,
        }
    }

    #[test]
    fn content_is_escaped_and_questions_stay_on_screen() {
        let xml = content(&notice(
            Kind::Ask,
            "Move <all> \"photos\" & videos?",
            &["Yes", "No"],
        ));
        assert!(
            xml.contains("Move &lt;all&gt; &quot;photos&quot; &amp; videos?"),
            "{xml}"
        );
        assert!(xml.contains("scenario=\"reminder\""), "{xml}");
        assert!(
            xml.contains("arguments=\"id=4&amp;do=answer&amp;n=1\""),
            "{xml}"
        );
        let progress = content(&notice(Kind::Progress, "Copying", &[]));
        assert!(
            progress.contains("{body}") && progress.contains("<progress"),
            "{progress}"
        );
        assert!(!progress.contains("scenario"), "{progress}");
        assert!(!content(&notice(Kind::Info, "Hi", &[])).contains("<actions>"));
        // Every kind parses as XML.
        for kind in [
            Kind::Info,
            Kind::Progress,
            Kind::Done,
            Kind::Stuck,
            Kind::Attention,
            Kind::Ask,
        ] {
            let document = XmlDocument::new().unwrap();
            document
                .LoadXml(&HSTRING::from(content(&notice(kind, "a & b", &["x"]))))
                .unwrap();
        }
    }

    #[test]
    fn buttons_become_replies() {
        OPTIONS
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(9, vec!["Yes".into(), "No".into()]);
        assert_eq!(
            parse_arguments("id=9&do=answer&n=1"),
            Some((9, Reply::Chose("No".into())))
        );
        assert_eq!(parse_arguments("id=9&do=stop"), Some((9, Reply::Stop)));
        assert_eq!(parse_arguments("id=9&do=ok"), Some((9, Reply::Dismissed)));
        assert_eq!(parse_arguments("id=9&do=open"), None);
        assert_eq!(parse_arguments("id=9&do=answer&n=7"), None);
        assert_eq!(parse_arguments("nonsense"), None);
        assert_eq!(opened("id=9&do=open"), Some(9));
        assert_eq!(opened("id=9&do=stop"), None);
    }

    #[test]
    fn each_data_folder_has_its_own_identity() {
        let a = identity(Path::new(r"C:\Temp\one"));
        let b = identity(Path::new(r"C:\Temp\two"));
        assert_ne!(a.app, b.app);
        assert_ne!(a.class, b.class);
        assert!(a.temporary);
        assert_eq!(a, identity(Path::new(r"C:\TEMP\one\")));
    }
}
