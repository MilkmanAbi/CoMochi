//! Shows the guide panel next to a spot, for looking at it.
//! Usage: panel_probe [seconds]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use comochi_core::model::Rect;
    use comochi_core::present::Panel;
    comochi_win::init().expect("init");
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    comochi_win::panel::show(&Panel {
        heading: "CoMochi \u{00B7} Step 2 of 4".into(),
        text: "Press Save to keep your letter.".into(),
        buttons: vec![
            "Show me again".into(),
            "Do it for me".into(),
            "I'm lost".into(),
        ],
        near: Some(Rect {
            x: 700,
            y: 300,
            w: 120,
            h: 40,
        }),
    })
    .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(seconds));
    println!("presses: {:?}", comochi_win::panel::presses());
}
