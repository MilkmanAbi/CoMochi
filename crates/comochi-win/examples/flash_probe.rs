//! Makes a small window flash for attention, to look at the card it gets. It
//! starts the card watcher itself, so no daemon, keys or settings are touched.
//! Usage: flash_probe [seconds]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::*;

    comochi_win::init().expect("init");
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let _watch = comochi_win::access::AlertWatch::start(
        Duration::from_secs(15),
        "Go to the window to answer.".into(),
    )
    .expect("the watcher");
    unsafe {
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("CoMochi flash test: a message from Sam"),
            WS_OVERLAPPEDWINDOW,
            80,
            80,
            420,
            160,
            None,
            None,
            None,
            None,
        )
        .expect("a test window");
        // In the background: a window in front needs no card.
        let _ = ShowWindow(window, SW_SHOWMINNOACTIVE);
        let before = GetForegroundWindow();
        let flash = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: window,
            dwFlags: FLASHW_TRAY,
            uCount: 5,
            dwTimeout: 0,
        };
        let start = Instant::now();
        let mut flashed = false;
        let mut reported = false;
        while start.elapsed() < Duration::from_secs(seconds) {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            if !flashed && start.elapsed() >= Duration::from_secs(1) {
                flashed = true;
                let _ = FlashWindowEx(&flash);
            }
            if !reported && start.elapsed() >= Duration::from_secs(4) {
                reported = true;
                let card = FindWindowW(w!("CoMochiAlerts"), None);
                println!(
                    "card showing: {}",
                    card.is_ok_and(|c| IsWindowVisible(c).as_bool())
                );
                println!("focus unmoved: {}", GetForegroundWindow() == before);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = DestroyWindow(window);
    }
}
