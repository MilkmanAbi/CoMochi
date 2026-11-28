//! Measures which ways of acting on a classic control take the foreground.
//! Usage: focus_probe <path to comochi-testapp.exe>

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    probe::run()
}

#[cfg(windows)]
mod probe {
    use comochi_core::Node;
    use comochi_win::uia::Walker;
    use comochi_win::{act, win};
    use std::time::Duration;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Accessibility::IUIAutomationElement;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, PostMessageW, SetForegroundWindow, SetWindowLongPtrW, BM_CLICK,
        GWL_EXSTYLE, WM_LBUTTONDOWN, WM_LBUTTONUP, WS_EX_NOACTIVATE,
    };

    fn find<'a>(node: &'a Node, name: &str, role: &str) -> Option<&'a Node> {
        if node.name == name && node.role.label() == role {
            return Some(node);
        }
        node.children.iter().find_map(|c| find(c, name, role))
    }

    pub fn run() {
        comochi_win::init().expect("init");
        let fixture = std::env::args().nth(1).expect("fixture path");
        let walker = Walker::new().expect("uia");
        let cases: &[(&str, &str, &str)] = &[
            ("uia invoke", "Apply", "button"),
            ("post BM_CLICK", "Apply", "button"),
            ("post mouse", "Apply", "button"),
            ("uia toggle", "Enable thing", "check"),
            ("post BM_CLICK", "Enable thing", "check"),
            ("uia select", "row 02", "item"),
            ("uia set value", "Name", "edit"),
            ("guard invoke", "Apply", "button"),
            ("guard BM_CLICK", "Apply", "button"),
            ("guard toggle", "Enable thing", "check"),
            ("guard set value", "Name", "edit"),
            ("guard dialog", "Open dialog", "button"),
        ];
        for (index, &(how, name, role)) in cases.iter().enumerate() {
            let log = std::env::temp_dir().join(format!("probe-{index}.log"));
            let _ = std::fs::remove_file(&log);
            let title = format!("focus-probe {index}");
            let home = win::foreground();
            let mut child = std::process::Command::new(&fixture)
                .arg(&log)
                .arg(&title)
                .spawn()
                .expect("spawn");
            std::thread::sleep(Duration::from_millis(600));
            let target = win::list()
                .into_iter()
                .find(|w| w.title == title)
                .expect("window");
            let started = win::foreground();
            if started == target.id {
                println!("{how:>14} {name}: fixture was already foreground at start");
            }
            let tree = walker.snapshot(win::handle(target.id)).expect("tree");
            let node = find(&tree.root, name, role).expect("element");
            let element: &IUIAutomationElement = &tree.elements[node.handle.unwrap() as usize];
            let native = unsafe { element.CurrentNativeWindowHandle() }.unwrap_or_default();
            let before = win::foreground();
            let guarded = how.starts_with("guard");
            let root = win::handle(target.id);
            let style = unsafe { GetWindowLongPtrW(root, GWL_EXSTYLE) };
            if guarded {
                unsafe {
                    SetWindowLongPtrW(root, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize)
                };
            }
            let result = match how {
                "guard invoke" | "guard toggle" | "guard dialog" => {
                    act::press(element, root, Default::default())
                        .map(str::to_string)
                        .map_err(|r| r.detail)
                }
                "guard set value" => act::set_value(element, "x")
                    .map(str::to_string)
                    .map_err(|r| r.detail),
                "guard BM_CLICK" => unsafe {
                    PostMessageW(Some(native), BM_CLICK, WPARAM(0), LPARAM(0))
                        .map(|_| "bm_click".to_string())
                        .map_err(|e| e.message())
                },
                "uia invoke" | "uia toggle" | "uia select" => {
                    act::press(element, win::handle(target.id), Default::default())
                        .map(str::to_string)
                        .map_err(|r| r.detail)
                }
                "uia set value" => act::set_value(element, "x")
                    .map(str::to_string)
                    .map_err(|r| r.detail),
                "post BM_CLICK" => unsafe {
                    PostMessageW(Some(native), BM_CLICK, WPARAM(0), LPARAM(0))
                        .map(|_| "bm_click".to_string())
                        .map_err(|e| e.message())
                },
                _ => unsafe {
                    let at = LPARAM((5 << 16) | 5);
                    let _ = PostMessageW(Some(native), WM_LBUTTONDOWN, WPARAM(1), at);
                    PostMessageW(Some(native), WM_LBUTTONUP, WPARAM(0), at)
                        .map(|_| "mouse".to_string())
                        .map_err(|e| e.message())
                },
            };
            std::thread::sleep(Duration::from_millis(400));
            if guarded {
                unsafe { SetWindowLongPtrW(root, GWL_EXSTYLE, style) };
            }
            let after = win::foreground();
            let (owner, _) = win::pid_and_thread(win::handle(after));
            if owner == child.id() {
                let ok = unsafe { SetForegroundWindow(win::handle(before)) }.as_bool();
                std::thread::sleep(Duration::from_millis(100));
                println!(
                    "{:>14} foreground went to the fixture; restore accepted={ok} restored={}",
                    "",
                    win::foreground() == before
                );
            }
            let stole = after == target.id && before != target.id;
            let effects = std::fs::read_to_string(&log)
                .unwrap_or_default()
                .replace('\n', " ");
            println!(
                "{how:>14} {name:<13} result={result:?} stole_foreground={stole} native_hwnd={} log=[{effects}]",
                !native.is_invalid()
            );
            let _ = child.kill();
            let _ = child.wait();
            unsafe {
                let _ = SetForegroundWindow(win::handle(home));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}
