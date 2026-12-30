//! The real programs, end to end: `mochictl` (as an MCP server and as commands),
//! the daemon it starts, and the test app.
//!
//! Every test has its own data folder, so its own daemon, allows only the test
//! app, and works in background mode: nothing here takes your focus or pointer,
//! or touches any other window.
//!
//! One extra test uses the real mouse and keyboard on the test app. It runs only
//! when `COMOCHI_REAL_INPUT=1`, and moves your focus for a few seconds.

#![cfg(windows)]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Once;
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetDlgItem, GetForegroundWindow, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER,
};

const CTL: &str = env!("CARGO_BIN_EXE_mochictl");

/// Tests that use the real mouse and keyboard take turns: there is one of each.
static REAL_INPUT: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Whether real-input tests may run, and the turn to run one.
fn real_input_turn() -> Option<std::sync::MutexGuard<'static, ()>> {
    if std::env::var_os("COMOCHI_REAL_INPUT").is_none() {
        eprintln!("skipped: set COMOCHI_REAL_INPUT=1 to use the real mouse and keyboard");
        return None;
    }
    Some(REAL_INPUT.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The folder holding the built programs, after building the other two.
fn programs() -> PathBuf {
    static BUILD: Once = Once::new();
    let folder = Path::new(CTL)
        .parent()
        .expect("target folder")
        .to_path_buf();
    BUILD.call_once(|| {
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "-q", "-p", "mochid", "-p", "comochi-testapp"]);
        if folder.ends_with("release") {
            build.arg("--release");
        }
        assert!(build.status().expect("run cargo").success(), "build failed");
    });
    folder
}

/// A data folder with its own daemon, stopped and removed afterwards.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str, config: Value) -> Home {
        programs();
        let dir = std::env::temp_dir().join(format!("comochi-e2e-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Tests do not ring on the person's computer.
        let mut config = config;
        config["notify"] = json!({"sound": false});
        std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
        Home(dir)
    }

    fn quiet(tag: &str) -> Home {
        Home::new(
            tag,
            json!({"approval": "allow", "only": ["comochi-testapp"], "mode": "background"}),
        )
    }

    fn command(&self) -> Command {
        let mut command = Command::new(CTL);
        command
            .env("COMOCHI_HOME", &self.0)
            // The access tools say in their reply what they would say aloud.
            .env("COMOCHI_ACCESS_SILENT", "1")
            .env_remove("COMOCHI_SESSION");
        command
    }

    /// One command, one process.
    fn run(&self, args: &[&str]) -> (i32, String) {
        let output = self.command().args(args).output().expect("run mochictl");
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.code().unwrap_or(-1), text)
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        let (code, text) = self.run(args);
        assert_eq!(code, 0, "{args:?} failed:\n{text}");
        text
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run(&["daemon", "stop"]);
        // Kept for inspection when a test fails.
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Mcp {
    fn start(home: &Home) -> Mcp {
        let mut child = home
            .command()
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start mochictl mcp");
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Mcp {
            child,
            input,
            output,
            next: 0,
        }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let line = json!({"jsonrpc":"2.0","id":self.next,"method":method,"params":params});
        writeln!(self.input, "{line}").unwrap();
        self.input.flush().unwrap();
        let mut reply = String::new();
        self.output.read_line(&mut reply).unwrap();
        let reply: Value =
            serde_json::from_str(&reply).unwrap_or_else(|e| panic!("bad reply {reply:?}: {e}"));
        assert_eq!(reply["id"], self.next);
        reply
    }

    fn call(&mut self, tool: &str, args: Value) -> (String, bool, Value) {
        let reply = self.rpc("tools/call", json!({"name": tool, "arguments": args}));
        let result = reply["result"].clone();
        assert!(result.is_object(), "{reply}");
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string();
        (text, result["isError"] == true, result)
    }

    /// A call that must succeed.
    #[track_caller]
    fn ok(&mut self, tool: &str, args: Value) -> String {
        let (text, error, _) = self.call(tool, args.clone());
        assert!(!error, "{tool} {args} failed:\n{text}");
        text
    }

    /// A call that must be refused with `needle` in the message.
    #[track_caller]
    fn refused(&mut self, tool: &str, args: Value, needle: &str) -> String {
        let (text, error, _) = self.call(tool, args.clone());
        assert!(error, "{tool} {args} should have failed:\n{text}");
        assert!(text.contains(needle), "wanted `{needle}` in:\n{text}");
        text
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Fixture {
    child: Child,
    log: PathBuf,
    title: String,
}

impl Fixture {
    fn start(home: &Home, tag: &str) -> Fixture {
        let log = home.0.join(format!("{tag}.log"));
        let title = format!("comochi-testapp {tag} {}", std::process::id());
        let child = Command::new(programs().join("comochi-testapp.exe"))
            .arg(&log)
            .arg(&title)
            .spawn()
            .expect("start the test app");
        let fixture = Fixture { child, log, title };
        fixture.expect("ready");
        fixture
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    #[track_caller]
    fn expect(&self, entry: &str) {
        let start = Instant::now();
        while !self.log().lines().any(|l| l == entry) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "the app never logged `{entry}`; log:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn is_foreground(&self) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
        pid == self.child.id()
    }

    #[track_caller]
    fn assert_not_foreground(&self, after: &str) {
        assert!(!self.is_foreground(), "took the foreground after {after}");
    }

    /// Puts the Name box where the on-screen notice is, and says how they
    /// overlap. Panics if no notice is showing.
    fn move_edit_under_the_notice(&self, mcp: &mut Mcp, w: u64, name: u64) -> String {
        // The notice appears with the first action.
        mcp.ok("act", json!({"w": w, "steps": [["click", name]]}));
        std::thread::sleep(Duration::from_millis(300));
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let notice = FindWindowW(w!("CoMochiNotice"), None).expect("the notice window");
            assert!(IsWindowVisible(notice).as_bool(), "no notice on screen");
            let window = FindWindowW(None, &HSTRING::from(self.title.as_str())).unwrap();
            let edit = GetDlgItem(Some(window), 101).unwrap();
            let (mut n, mut e, mut f) = (RECT::default(), RECT::default(), RECT::default());
            GetWindowRect(notice, &mut n).unwrap();
            GetWindowRect(edit, &mut e).unwrap();
            GetWindowRect(window, &mut f).unwrap();
            let dx = (n.left + n.right) / 2 - (e.left + e.right) / 2;
            let dy = (n.top + n.bottom) / 2 - (e.top + e.bottom) / 2;
            SetWindowPos(
                window,
                None,
                f.left + dx,
                f.top + dy,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
            GetWindowRect(edit, &mut e).unwrap();
            let (x, y) = ((e.left + e.right) / 2, (e.top + e.bottom) / 2);
            assert!(
                x > n.left && x < n.right && y > n.top && y < n.bottom,
                "the box is not under the notice: edit {e:?} notice {n:?}"
            );
            format!("edit centre ({x}, {y}) lies under the notice {n:?}")
        }
    }

    /// This window's number in an `apps` listing.
    #[track_caller]
    fn number(&self, apps: &str) -> u64 {
        let line = apps
            .lines()
            .find(|l| l.contains(&self.title))
            .unwrap_or_else(|| panic!("not listed:\n{apps}"));
        line.split_whitespace().next().unwrap()[1..]
            .parse()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The ref on the first line containing `needle`.
#[track_caller]
fn find(text: &str, needle: &str) -> u64 {
    let line = text
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("`{needle}` not in:\n{text}"));
    line.split_whitespace()
        .find_map(|w| w.parse().ok())
        .unwrap_or_else(|| panic!("no ref on `{line}`"))
}

#[track_caller]
fn version(text: &str) -> String {
    let after = text
        .split(" v=")
        .nth(1)
        .unwrap_or_else(|| panic!("no version:\n{text}"));
    let token = after.split_whitespace().next().unwrap();
    token.rsplit('>').next().unwrap().to_string()
}

#[test]
fn mcp_protocol_and_refusals() {
    let home = Home::quiet("protocol");
    let mut mcp = Mcp::start(&home);
    let old = mcp.rpc("initialize", json!({"protocolVersion": "2025-06-18"}));
    assert_eq!(old["result"]["serverInfo"]["name"], "comochi");
    let list = mcp.rpc("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["apps", "state", "look", "act", "assist", "guide", "notify", "mode", "awake"]
    );
    println!(
        "tool definitions: {} chars",
        list["result"]["tools"].to_string().len()
    );

    mcp.refused("state", json!({}), "missing w");
    mcp.refused("state", json!({"w": 999}), "no window");
    mcp.refused("apps", json!({"open": "cmd"}), "denied");
    mcp.refused("apps", json!({"open": "thing.bat"}), "denied");
    mcp.refused("apps", json!({"open": "notepad"}), "denied");
    let mode = mcp.ok("mode", json!({}));
    assert!(mode.starts_with("mode background"), "{mode}");
}

#[test]
fn mcp_drives_the_test_app_without_taking_focus() {
    let home = Home::quiet("drive");
    let fixture = Fixture::start(&home, "drive");
    let mut mcp = Mcp::start(&home);

    // Only the allowed app is visible at all.
    let apps = mcp.ok("apps", json!({}));
    assert!(
        apps.lines()
            .all(|l| l.contains("comochi-testapp") || l.starts_with('(')),
        "{apps}"
    );
    let w = fixture.number(&apps);
    mcp.refused(
        "act",
        json!({"w": w, "steps": [["click", 1]]}),
        "call state first",
    );

    let state = mcp.ok("state", json!({"w": w}));
    println!("--- state ({} chars)\n{state}", state.len());
    let name = find(&state, "edit \"Name\"");
    let apply = find(&state, "button \"Apply\"");
    let check = find(&state, "check \"Enable thing\"");
    let secret = find(&state, "\"Secret\"");
    let secret_edit = state
        .lines()
        .find(|l| l.contains(" pw"))
        .map(|l| find(l, "pw"))
        .unwrap_or(secret);
    let disabled = find(&state, "button \"Disabled\"");
    let open = find(&state, "button \"Open dialog\"");

    // Set and click in one call; the result already holds the change.
    let result = mcp.ok(
        "act",
        json!({"w": w, "steps": [["set", name, "hello"], ["click", apply]]}),
    );
    println!("--- act ({} chars)\n{result}", result.len());
    fixture.expect("apply:hello");
    assert!(result.starts_with("ok 2/2"), "{result}");
    assert!(result.contains("applied: hello"), "{result}");
    assert!(
        !result.contains("button \"Disabled\""),
        "unchanged lines resent:\n{result}"
    );
    fixture.assert_not_foreground("set and click");

    // String steps, and numbers sent as strings.
    let result = mcp.ok(
        "act",
        json!({"w": w.to_string(), "steps": [
            format!("set {name} 'C:\\temp\\new'"),
            ["click", apply.to_string()]
        ]}),
    );
    fixture.expect("apply:C:\\temp\\new");
    assert!(result.starts_with("ok 2/2"), "{result}");

    // Typing inserts through the control without focus.
    mcp.ok(
        "act",
        json!({"w": w, "steps": [["set", name, "abc"], ["type", name, " xyz"], ["click", apply]]}),
    );
    assert!(
        fixture
            .log()
            .lines()
            .any(|l| l.starts_with("apply:") && l.contains("xyz")),
        "{}",
        fixture.log()
    );
    fixture.assert_not_foreground("type");

    let result = mcp.ok("act", json!({"w": w, "steps": [["click", check]]}));
    fixture.expect("check:1");
    assert!(result.contains(" chk"), "{result}");
    fixture.assert_not_foreground("checkbox");

    // Refusals, with nothing happening in the app.
    for (steps, why) in [
        (json!([["type", secret_edit, "pw"]]), "password"),
        (json!([["set", secret_edit, "pw"]]), "password"),
        (json!([["click", disabled]]), "disabled"),
        (json!([["click", 9999]]), "stale"),
        (json!([["key", "ctrl+a"]]), "needs_foreground"),
        (json!([["key", "win+r"]]), "denied"),
        (json!([["teleport", 1]]), "ops:"),
    ] {
        mcp.refused("act", json!({"w": w, "steps": steps}), why);
    }
    // A bad later step stops the whole batch before the first one runs.
    let before = fixture.log();
    mcp.refused(
        "act",
        json!({"w": w, "steps": [["click", apply], ["nonsense"]]}),
        "step 2",
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fixture.log(), before);
    assert!(!fixture.log().contains("secret:changed"));
    assert!(!fixture.log().contains("disabled:clicked"));

    // A modal dialog hides the window behind it.
    let result = mcp.ok("act", json!({"w": w, "steps": [["click", open]]}));
    println!("--- dialog open\n{result}");
    fixture.expect("dialog:open");
    assert!(result.contains("behind modal"), "{result}");
    fixture.assert_not_foreground("opening a dialog");
    mcp.refused(
        "act",
        json!({"w": w, "steps": [["click", apply]]}),
        "behind_modal",
    );
    let ok = find(&result, "button \"OK\"");
    let result = mcp.ok("act", json!({"w": w, "steps": [["click", ok]]}));
    fixture.expect("dialog:ok");
    assert!(result.contains("back "), "{result}");
    fixture.assert_not_foreground("closing a dialog");

    // Versions.
    let now = mcp.ok("state", json!({"w": w}));
    let same = mcp.ok("state", json!({"w": w, "since": version(&now)}));
    assert!(same.ends_with("no change"), "{same}");
    let lost = mcp.ok("state", json!({"w": w, "since": "nope"}));
    assert!(lost.contains("not held"), "{lost}");

    // Search, including list rows that are scrolled out of view.
    let found = mcp.ok("state", json!({"w": w, "q": "row 4"}));
    assert!(found.contains("row 4"), "{found}");
    assert!(!found.contains("button \"Apply\""), "{found}");

    // Pixels, and a click addressed by pixel.
    mcp.refused(
        "act",
        json!({"w": w, "steps": [["click", [5, 5]]]}),
        "no_picture",
    );
    let (note, error, result) = mcp.call("look", json!({"w": w, "marks": true}));
    assert!(!error, "{note}");
    let image = &result["content"][1];
    assert_eq!(image["mimeType"], "image/jpeg");
    let data = image["data"].as_str().unwrap();
    println!("--- look {note}, {} base64 chars", data.len());
    assert!(data.len() > 1000 && data.len() < 200_000);
    mcp.refused(
        "act",
        json!({"w": w, "steps": ["click @90000,5"]}),
        "outside",
    );

    // Something scrolled out of view cannot be pictured until it is shown.
    let hidden = mcp.ok("state", json!({"w": w, "q": "row 40"}));
    let row = find(&hidden, "\"row 40\"");
    mcp.refused("look", json!({"w": w, "at": row}), "off_screen");
    let shown = mcp.ok("act", json!({"w": w, "steps": [["invoke", row, "show"]]}));
    assert!(shown.starts_with("ok 1/1 shown"), "{shown}");
    let (text, error, _) = mcp.call("look", json!({"w": w, "at": row}));
    assert!(!error, "{text}");
    fixture.assert_not_foreground("scrolling a row into view");

    // Closing is reported, and the window is gone afterwards.
    let closed = mcp.ok("act", json!({"w": w, "steps": [["key", "alt+f4"]]}));
    assert!(closed.contains("window closed"), "{closed}");
    mcp.refused("state", json!({"w": w}), "closed");

    // The audit log names actions but never what was typed.
    let audit = std::fs::read_to_string(home.0.join("audit.jsonl")).unwrap();
    assert!(audit.contains("\"op\":\"click\""), "{audit}");
    assert!(
        !audit.contains("hello") && !audit.contains("xyz"),
        "{audit}"
    );
}

#[test]
fn an_agent_with_only_a_shell_can_do_the_same() {
    let home = Home::quiet("cli");
    let fixture = Fixture::start(&home, "cli");

    let apps = home.ok(&["apps"]);
    let w = fixture.number(&apps).to_string();
    let w = w.as_str();
    // Each call is its own process; the daemon remembers the refs.
    let state = home.ok(&["state", w]);
    let name = find(&state, "edit \"Name\"");
    let apply = find(&state, "button \"Apply\"");
    let result = home.ok(&[
        "act",
        w,
        &format!("set {name} 'from the shell'"),
        &format!("click {apply}"),
    ]);
    fixture.expect("apply:from the shell");
    assert!(result.starts_with("ok 2/2"), "{result}");

    let delta = home.ok(&["state", w, "--since", &version(&state)]);
    assert!(delta.contains("applied: from the shell"), "{delta}");
    home.ok(&["type", w, " and more", "--into", &name.to_string()]);
    home.ok(&["click", w, &apply.to_string()]);
    // Text goes in at the cursor, which setting a value leaves at the start.
    fixture.expect("apply: and morefrom the shell");
    fixture.assert_not_foreground("commands");

    // Another session has its own view.
    let (code, text) = home.run(&["--session", "other", "act", w, "click 2"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("call state first"), "{text}");

    let picture = home.0.join("shot.jpg");
    let text = home.ok(&["look", w, "--out", picture.to_str().unwrap()]);
    assert!(text.contains("picture: "), "{text}");
    assert!(std::fs::read(&picture).unwrap().starts_with(&[0xFF, 0xD8]));

    assert_eq!(home.run(&["state", "999"]).0, 1);
    assert_eq!(home.run(&["frobnicate"]).0, 2);
    assert_eq!(home.run(&["act", w]).0, 2);
    let (code, text) = home.run(&["--only", "notepad", "--session", "narrow", "state", w]);
    assert_eq!(code, 1, "{text}");

    let reply = home.ok(&["--json", "status"]);
    let reply: Value = serde_json::from_str(reply.trim()).unwrap();
    assert_eq!(reply["ok"], true);
    let guide = home.ok(&["guide"]);
    assert!(guide.contains("mochictl act"), "{guide}");
}

#[test]
fn holds_are_released_and_the_daemon_comes_back() {
    let home = Home::quiet("daemon");
    // Keeping the screen on changes no power setting, so nothing is asked.
    let held = home.ok(&["awake", "on", "--display", "--minutes", "2"]);
    assert!(held.contains("awake: on, screen stays on"), "{held}");
    assert!(!home.0.join("power-journal.json").exists());
    let status = home.ok(&["status"]);
    assert!(status.contains("cli: screen on"), "{status}");
    let released = home.ok(&["awake", "off"]);
    assert!(released.contains("awake: off"), "{released}");

    // An MCP client's open-ended hold goes when it disconnects.
    let mut mcp = Mcp::start(&home);
    mcp.ok("awake", json!({"display": true}));
    assert!(home.ok(&["status"]).contains("awake: on"));
    drop(mcp);
    let start = Instant::now();
    while !home.ok(&["status"]).contains("awake: off") {
        assert!(start.elapsed() < Duration::from_secs(5), "still held");
        std::thread::sleep(Duration::from_millis(100));
    }

    // A client survives the daemon being stopped under it.
    let mut mcp = Mcp::start(&home);
    mcp.ok("apps", json!({}));
    assert!(home.ok(&["daemon", "stop"]).contains("stopped"));
    assert!(home.ok(&["daemon", "status"]).contains("not running"));
    mcp.ok("apps", json!({}));
    assert!(home.ok(&["daemon", "status"]).contains("mode: background"));
}

#[test]
fn broken_settings_are_reported_not_ignored() {
    let home = Home::quiet("broken");
    home.ok(&["apps"]);
    std::fs::write(home.0.join("config.json"), "{\"aproval\":\"allow\"}").unwrap();
    let (code, text) = home.run(&["apps"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("config:"), "{text}");
}

#[test]
fn open_starts_a_program_without_taking_focus() {
    let home = Home::quiet("open");
    let mut mcp = Mcp::start(&home);
    let program = programs().join("comochi-testapp.exe");
    let opened = mcp.ok("apps", json!({"open": program.to_str().unwrap()}));
    assert!(opened.contains("comochi-testapp"), "{opened}");
    // Started without arguments it has this title. Other tests run test apps at
    // the same time, so the reply may have named one of theirs first.
    let start = Instant::now();
    let w: u64 = loop {
        let apps = mcp.ok("apps", json!({}));
        if let Some(line) = apps.lines().find(|l| l.ends_with("\"comochi-testapp\"")) {
            break line.split_whitespace().next().unwrap()[1..]
                .parse()
                .unwrap();
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "no window:\n{apps}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut title = [0u16; 64];
    let length = unsafe { GetWindowTextW(GetForegroundWindow(), &mut title) };
    assert_ne!(
        String::from_utf16_lossy(&title[..length as usize]),
        "comochi-testapp",
        "the program took the foreground"
    );
    let closed = mcp.ok("act", json!({"w": w, "steps": ["key alt+f4"]}));
    assert!(closed.contains("window closed"), "{closed}");
}

/// The daemon that runs inside a separate desktop, here run in this one and
/// only read from.
#[test]
fn the_worker_serves_its_parent_and_leaves_with_it() {
    let home = Home::quiet("worker");
    // Stands in for the main daemon, whose exit the worker follows.
    let mut parent = Fixture::start(&home, "parent");
    let window = Fixture::start(&home, "worker");
    let mut worker = Command::new(programs().join("mochid.exe"))
        .args(["--worker", &parent.child.id().to_string(), "--home"])
        .arg(&home.0)
        .spawn()
        .expect("start the worker");
    let pipe = comochi_ipc::worker_pipe(&comochi_ipc::pipe_name(&home.0).unwrap());
    let mut client =
        comochi_ipc::Client::connect(&pipe, "relayed", Duration::from_secs(10)).unwrap();
    let mut call = |method: &str, params: Value| {
        let reply = client.call(method, params).unwrap();
        (reply.ok, reply.joined_text())
    };

    let (ok, mode) = call("mode", json!({}));
    assert!(ok && mode.starts_with("mode separate"), "{mode}");
    let (ok, apps) = call("apps", json!({}));
    assert!(ok, "{apps}");
    let w = window.number(&apps);
    let (ok, state) = call("state", json!({"w": w}));
    assert!(ok && state.contains("button \"Apply\""), "{state}");
    // The machine and the mode belong to the main daemon.
    let (ok, text) = call("mode", json!({"set": "takeover"}));
    assert!(!ok && text.contains("main desktop"), "{text}");
    let (ok, text) = call("awake", json!({"on": true}));
    assert!(!ok, "{text}");

    parent.child.kill().unwrap();
    let start = Instant::now();
    while worker.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(5) {
            let _ = worker.kill();
            panic!("the worker outlived its parent");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The size of the picture in a `look` reply, `w1 300x200`.
fn picture_size(note: &str) -> (u32, u32) {
    let size = note.split_whitespace().nth(1).expect("a size");
    let (w, h) = size.split_once('x').expect("WxH");
    (w.parse().unwrap(), h.parse().unwrap())
}

/// The middle of an element, as a pixel target: crop a picture to it.
fn middle_of(mcp: &mut Mcp, w: u64, r: u64) -> String {
    let (note, error, _) = mcp.call("look", json!({"w": w, "at": r}));
    assert!(!error, "{note}");
    let (pw, ph) = picture_size(&note);
    format!("@{},{}", pw / 2, ph / 2)
}

#[test]
fn background_wheel_and_tab_reach_classic_controls() {
    let home = Home::quiet("keyboard");
    let fixture = Fixture::start(&home, "keyboard");
    let mut mcp = Mcp::start(&home);
    let w = fixture.number(&mcp.ok("apps", json!({})));
    let state = mcp.ok("state", json!({"w": w}));
    let pad = find(&state, "button \"Pad\"");
    let apply = find(&state, "button \"Apply\"");

    let order = mcp.ok("state", json!({"w": w, "tabs": true}));
    println!("--- tab order\n{order}");
    assert!(order.contains("button \"Apply\""), "{order}");
    assert!(!order.contains("\"Disabled\""), "{order}");

    let at = middle_of(&mut mcp, w, pad);
    mcp.ok(
        "act",
        json!({"w": w, "steps": [format!("scroll {at} down")]}),
    );
    fixture.expect("pad:wheel -120");
    mcp.refused(
        "act",
        json!({"w": w, "steps": [format!("drag {pad} {apply}")]}),
        "needs_foreground",
    );

    let result = mcp.ok(
        "act",
        json!({"w": w, "steps": [format!("tab {apply}"), "key space"]}),
    );
    println!("--- tab\n{result}");
    assert!(result.contains("tab+"), "{result}");
    fixture.expect("apply:");
    fixture.assert_not_foreground("tabbing in the background");
}

/// Presses a button on one of the daemon's notifications, the way Windows
/// does when the person presses it.
fn press(home: &Home, arguments: &str) {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Notifications::INotificationActivationCallback;
    let identity = comochi_win::toast::identity(&home.0);
    let start = Instant::now();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        loop {
            match CoCreateInstance::<_, INotificationActivationCallback>(
                &identity.class,
                None,
                CLSCTX_LOCAL_SERVER,
            ) {
                Ok(callback) => {
                    callback
                        .Activate(
                            &HSTRING::from(identity.app.as_str()),
                            &HSTRING::from(arguments),
                            &[],
                        )
                        .unwrap();
                    println!("pressed {arguments} after {:?}", start.elapsed());
                    return;
                }
                Err(e) => assert!(start.elapsed() < Duration::from_secs(10), "{e}"),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn notices_reach_the_person_and_their_answers_come_back() {
    let home = Home::quiet("notify");
    let shown = home.ok(&[
        "notify",
        "Looking for your photos",
        "--kind",
        "progress",
        "--percent",
        "20",
    ]);
    assert!(shown.trim().starts_with("n1 shown"), "{shown}");
    // A question waits for the answer.
    let asking = home
        .command()
        .args([
            "notify",
            "Put them in a folder?",
            "--option",
            "Yes",
            "--option",
            "No",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    // Tapping the message itself answers nothing (the answer below would
    // otherwise be "closed"); the question comes back to be answered.
    press(&home, "id=2&do=open");
    std::thread::sleep(Duration::from_millis(300));
    press(&home, "id=2&do=answer&n=0");
    let answer = asking.wait_with_output().unwrap();
    let answer = String::from_utf8_lossy(&answer.stdout);
    println!("answer {answer}");
    // Do not disturb or a full-screen app sends it to the notification centre.
    if !answer.contains("quietly") {
        assert_eq!(answer.trim(), "n2 answer: Yes");
    }
    // Stop on the progress notification holds the agent, like Esc.
    press(&home, "id=1&do=stop");
    let fixture = Fixture::start(&home, "notify");
    let w = fixture.number(&home.ok(&["apps"]));
    home.ok(&["state", &w.to_string()]);
    let start = Instant::now();
    loop {
        let (code, text) = home.run(&["act", &w.to_string(), "key tab"]);
        if code == 1 && text.contains("stopped") {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{text}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let recent = home.ok(&["notify"]);
    assert!(
        recent.contains("n1 progress \"Looking for your photos\" - the user pressed Stop"),
        "{recent}"
    );
}
/// Drags, hovering and finger gestures, with the real pointer and touch
/// injection, on the test app's pad only.
#[test]
fn gestures_with_real_input() {
    let Some(_turn) = real_input_turn() else {
        return;
    };
    let home = Home::new(
        "gestures",
        json!({"approval": "allow", "only": ["comochi-testapp"]}),
    );
    let fixture = Fixture::start(&home, "gestures");
    let mut mcp = Mcp::start(&home);
    let w = fixture.number(&mcp.ok("apps", json!({})));
    let state = mcp.ok("state", json!({"w": w}));
    let pad = find(&state, "button \"Pad\"");
    let apply = find(&state, "button \"Apply\"");
    let open = find(&state, "button \"Open dialog\"");

    let tabbed = mcp.ok(
        "act",
        json!({"w": w, "steps": [format!("tab {open}"), format!("tab {apply}")]}),
    );
    println!("--- tab\n{tabbed}");
    assert!(tabbed.contains("tab-"), "Shift+Tab back to Apply: {tabbed}");

    let at = middle_of(&mut mcp, w, pad);
    let (x, y) = at[1..].split_once(',').unwrap();
    let (x, y): (i32, i32) = (x.parse().unwrap(), y.parse().unwrap());
    let right = format!("@{},{}", x + 60, y);
    for (steps, entry) in [
        (vec![format!("scroll {at} up 1")], "pad:wheel 120"),
        (vec![format!("hover {pad} 1")], "pad:hover"),
        (vec![format!("drag {at} {right}")], "pad:drag"),
        (vec![format!("tap {pad}")], "pad:touch fingers=1 moved=0,0"),
        (
            vec![format!("hold {pad} 1")],
            "pad:touch fingers=1 moved=0,0 held=",
        ),
        (
            vec![format!("swipe {pad} left 10 2")],
            "pad:touch fingers=2 moved=-",
        ),
        (
            vec![format!("pinch {pad} out 2")],
            "pad:touch fingers=2 moved=-",
        ),
        (vec![format!("rotate {pad} 60")], "turn="),
        (
            vec![format!("draw {pad} 10,30 90,70 | 10,70 90,30")],
            "pad:pen moved=",
        ),
    ] {
        let before = fixture.log().lines().count();
        let result = mcp.ok("act", json!({"w": w, "steps": steps, "obs": "none"}));
        let start = Instant::now();
        loop {
            let log = fixture.log();
            let new: Vec<&str> = log.lines().skip(before).collect();
            if new.iter().any(|l| l.contains(entry)) {
                println!("{} -> {}", steps[0], new.join(" | "));
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{} did not log `{entry}`: {result}\n{}",
                steps[0],
                new.join("\n")
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let log = fixture.log();
    let pinch = log.lines().rev().find(|l| l.contains("gap=")).unwrap();
    println!("{pinch}");
}
/// Takeover mode with the real mouse and keyboard, on the test app only.
#[test]
fn takeover_uses_real_input() {
    let Some(_turn) = real_input_turn() else {
        return;
    };
    let home = Home::new(
        "takeover",
        json!({"approval": "allow", "only": ["comochi-testapp"]}),
    );
    let fixture = Fixture::start(&home, "takeover");
    let mut mcp = Mcp::start(&home);
    let w = fixture.number(&mcp.ok("apps", json!({})));
    let state = mcp.ok("state", json!({"w": w}));
    let name = find(&state, "edit \"Name\"");
    let apply = find(&state, "button \"Apply\"");
    mcp.ok(
        "act",
        json!({"w": w, "steps": [["set", name, "old"], ["invoke", name, "focus"]]}),
    );
    assert!(
        fixture.is_foreground(),
        "takeover brings the window forward"
    );
    // Shortcuts, right-clicks and characters without a key need real input.
    // Setting a value leaves the cursor at the start, so shift+end selects all.
    let result = mcp.ok(
        "act",
        json!({"w": w, "steps": [
            ["key", "shift+end"], ["type", "replaced"], ["key", "é"],
            ["click", apply, "right"], ["click", apply]
        ]}),
    );
    println!("{result}");
    fixture.expect("apply:replacedé");
    let (_, error, picture) = mcp.call("look", json!({"w": w}));
    assert!(!error, "{picture}");

    // Hands-off: the notice stays up, and clicks pass through it. It needs the
    // machine to have been left alone for a moment.
    mcp.ok("mode", json!({"set": "handsoff"}));
    std::thread::sleep(Duration::from_millis(2500));
    let overlap = fixture.move_edit_under_the_notice(&mut mcp, w, name);
    let (text, error, _) = mcp.call(
        "act",
        json!({"w": w, "steps": [
            ["set", name, "under"], ["click", name, "right"], ["key", "esc"], ["click", apply]
        ]}),
    );
    if error && text.contains("paused") {
        eprintln!("hands-off part skipped: the mouse or keyboard was used\n{text}");
        return;
    }
    println!("{overlap}\n{text}");
    // Our own Escape closes the menu; only the person's Escape stops the agent.
    assert!(!error, "{text}");
    fixture.expect("apply:under");
}

/// A pretend model server: one scripted reply per request.
fn scripted_model(replies: Vec<Value>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for reply in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            asked.push(String::from_utf8(body).unwrap());
            let text = reply.to_string();
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
        asked
    });
    (url, server)
}

#[test]
fn a_small_model_fills_in_and_applies_a_form_through_simple_calls() {
    let home = Home::quiet("simple");
    let app = Fixture::start(&home, "simple");
    let words = home.ok(&["screen", &app.title]);
    assert!(words.contains("edit \"Name\""), "{words}");

    let call = |arguments: Value| {
        json!({"choices": [{"message": {"content": null, "tool_calls": [
            {"id": "1", "type": "function",
             "function": {"name": "do", "arguments": arguments.to_string()}}]}}]})
    };
    let (url, server) = scripted_model(vec![
        call(json!({"action": "fill", "target": "name", "text": "Mochi"})),
        call(json!({"action": "click", "target": "Aply"})),
        call(json!({"action": "click", "target": "Apply"})),
        json!({"choices": [{"message": {"content": "The form is applied."}}]}),
    ]);
    let said = home.ok(&[
        "run", "--url", &url, "--model", "tiny", "--window", &app.title, "apply", "the", "form",
        "for", "Mochi",
    ]);
    app.expect("apply:Mochi");
    assert!(said.contains("The form is applied."), "{said}");
    let asked = server.join().unwrap();
    assert!(asked[2].contains("Did you mean"), "{}", asked[2]);
    assert!(asked[3].contains("applied: Mochi"), "{}", asked[3]);
    app.assert_not_foreground("a model's run");
}

#[test]
fn the_person_s_tools_describe_a_window_and_keep_their_own_settings() {
    let home = Home::quiet("access");
    let app = Fixture::start(&home, "access");
    let title = app.title.as_str();
    let hints = home.ok(&["access", "hints", title]);
    assert!(hints.contains("Apply, button"), "{hints}");
    let read = home.ok(&["access", "read", title]);
    assert!(
        read.contains("text field") && read.contains("button"),
        "{read}"
    );
    let sounds = home.ok(&["access", "sounds", title]);
    assert!(sounds.contains(" notes. "), "{sounds}");

    let file = home.0.join("window.wav");
    let path = file.to_str().unwrap();
    home.ok(&["access", "save", path, title]);
    let wav = std::fs::read(&file).unwrap();
    assert!(wav.starts_with(b"RIFF") && wav.len() > 44_100);
    assert_ne!(
        home.run(&["access", "save", path, title]).0,
        0,
        "written over"
    );

    // The person's session cannot be claimed from outside.
    let (code, text) = home.run(&["--session", "person", "apps"]);
    assert!(code != 0 && text.contains("denied"), "{text}");

    home.ok(&["access", "set", "filter", "less-blue"]);
    home.ok(&["access", "set", "hints", "j"]);
    assert_ne!(home.run(&["access", "set", "leader", "a"]).0, 0);
    let status = home.ok(&["access"]);
    assert!(status.contains("access tools: off") && status.contains("less blue"));
    assert!(status.contains("j  hints"), "{status}");
    // The person's settings are their own file; the agents' one is untouched.
    let config = std::fs::read_to_string(home.0.join("config.json")).unwrap();
    assert!(!config.contains("filter"));
    assert!(home.0.join("access.json").exists());

    // Agents are not offered any of it.
    let mut mcp = Mcp::start(&home);
    let listed = mcp.rpc("tools/list", json!({})).to_string();
    assert!(!listed.contains("\"access\""));
    let reply = mcp.rpc(
        "tools/call",
        json!({"name": "access", "arguments": {"set": "on", "to": "on"}}),
    );
    assert!(reply["error"].is_object(), "{reply}");
    assert!(home.ok(&["access"]).contains("access tools: off"));
    app.assert_not_foreground("the access tools");
}

/// What the mochi on the desktop shows has to be true at that moment.
#[test]
fn what_is_going_on_is_told_even_while_an_agent_is_busy() {
    let home = Home::quiet("pulse");
    let app = Fixture::start(&home, "pulse");
    let apps = home.ok(&["apps"]);
    // Other tests have test apps open too.
    let ours = apps.lines().find(|l| l.contains(&app.title)).unwrap();
    let number = ours.trim_start_matches('w').split(' ').next().unwrap();
    let pipe = comochi_ipc::pipe_name(&home.0).unwrap();
    let mut client = comochi_ipc::Client::connect(&pipe, "buddy", Duration::from_secs(5)).unwrap();
    let mut pulse = || -> comochi_proto::Pulse {
        let asked = Instant::now();
        let reply = client
            .call(comochi_proto::method::PULSE, json!({}))
            .unwrap();
        assert!(asked.elapsed() < Duration::from_millis(500), "it waited");
        serde_json::from_str(&reply.joined_text()).unwrap()
    };
    assert!(pulse().working);
    std::thread::sleep(Duration::from_secs(3));
    let quiet = pulse();
    assert!(!quiet.working && !quiet.stopped && !quiet.listening && !quiet.thinking);
    // The engine is held up by an agent that waits for something.
    let mut busy = home
        .command()
        .args(["act", number, "wait text 'never there' 6"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(3200));
    assert!(busy.try_wait().unwrap().is_none(), "still waiting");
    assert!(pulse().working);
    busy.wait().unwrap();
    // The person looking around is not an agent at work, and what their tools
    // read out of a window is not passed on.
    std::thread::sleep(Duration::from_secs(3));
    home.ok(&["access", "read", app.title.as_str()]);
    let after = pulse();
    assert!(!after.working, "{after:?}");
    assert_eq!(after.words, "");
}
