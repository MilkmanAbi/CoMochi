//! How the daemon controls the viewer window of the separate desktop: window
//! messages to a window class named after the daemon's data folder.

/// `WM_APP`-based messages the viewer understands.
pub const SHOW: u32 = 0x8000 + 1;
pub const HIDE: u32 = 0x8000 + 2;
/// Disconnect and exit.
pub const QUIT: u32 = 0x8000 + 3;

/// The viewer's window class for the daemon listening on `pipe`.
pub fn window_class(pipe: &str) -> String {
    let tail = pipe.rsplit(['-', '\\']).next().unwrap_or("default");
    format!("CoMochiViewer-{tail}")
}
