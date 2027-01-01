//! The engine against a pretend computer: the rules of every mode, approvals,
//! keep-awake and its clean-up, without touching the real machine.

use comochi_core::approval::{Answer, Prompt, Question};
use comochi_core::awake::{Power, PowerStatus, Setting, Values};
use comochi_core::config::Config;
use comochi_core::notify::{Notice, Reply};
use comochi_core::platform::*;
use comochi_core::present::{Chime, Colours, Overlay, Panel, Presenter};
use comochi_core::separate::SeparateDesktop;
use comochi_core::{Actions, Backends, Engine, Flags, Node, Rect, Role, Setup};
use comochi_proto::{Request, Response};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FORM: WindowId = 10;
const OTHER: WindowId = 20;

struct World {
    foreground: WindowId,
    idle: Duration,
    /// Set by a test: press Esc / touch the mouse while the next step runs.
    stop_during_next: bool,
    touch_during_next: bool,
    stop: bool,
    touched: bool,
    value: String,
    status: String,
    log: Vec<String>,
    // Power.
    battery: bool,
    percent: u8,
    modern: bool,
    lid: Values,
    sleep: Values,
    held: (bool, bool),
    running: HashSet<u32>,
    clicks: Vec<(i32, i32)>,
    replies: Vec<(u64, Reply)>,
    stop_by_key: bool,
    /// The person switches agents off in this file.
    switch_off: Option<PathBuf>,
    /// The person's last click anywhere, and presses on the guide panel.
    last_click: Option<(i32, i32)>,
    presses: Vec<usize>,
    /// Points the person asked "what's this?" about.
    asked: Vec<(i32, i32)>,
    shown: u64,
    uac: bool,
    /// Waits for the window to stop changing, and whether it was still busy.
    waits: Vec<Settle>,
    busy: bool,
    /// The engine is the worker inside a separate desktop.
    worker: bool,
    /// Apps that run on the person's desktop, seen from the separate one.
    elsewhere: Vec<String>,
    /// Times a window was read.
    reads: u32,
    /// Pressing Apply opens another window.
    opens: bool,
    opened: bool,
    /// What the button is called.
    apply: String,
    /// The Apply button is not there.
    no_apply: bool,
    /// Grows when a test changes the window behind the engine's back.
    activity: u64,
    /// The Apply button's flags, and a text inside it.
    apply_flags: Flags,
    apply_child: Option<String>,
    /// What the button is called once the person has been asked.
    renamed: Option<(Arc<Person>, String)>,
    /// What holds the focus instead of an edit, and whether it is secret.
    field: Option<Role>,
    field_flags: Flags,
    /// The window cannot be read just now.
    unreadable: bool,
    /// A question is given up on after a moment.
    quick: bool,
    /// What the button turns into once a key is pressed.
    after_key: Option<String>,
}

impl World {
    fn button(&self) -> String {
        match &self.renamed {
            Some((person, name)) if !person.asked.lock().unwrap().is_empty() => name.clone(),
            _ => self.apply.clone(),
        }
    }
}

impl Default for World {
    fn default() -> Self {
        World {
            foreground: OTHER,
            idle: Duration::from_secs(60),
            stop_during_next: false,
            touch_during_next: false,
            stop: false,
            touched: false,
            value: String::new(),
            status: "waiting".into(),
            log: Vec::new(),
            battery: false,
            percent: 80,
            modern: true,
            lid: Values { ac: 1, dc: 1 },
            sleep: Values { ac: 1800, dc: 600 },
            held: (false, false),
            running: HashSet::from([777]),
            clicks: Vec::new(),
            replies: Vec::new(),
            stop_by_key: false,
            switch_off: None,
            last_click: None,
            presses: Vec::new(),
            asked: Vec::new(),
            shown: 0,
            uac: false,
            waits: Vec::new(),
            busy: false,
            worker: false,
            elsewhere: Vec::new(),
            reads: 0,
            opens: false,
            opened: false,
            apply: "Apply".into(),
            no_apply: false,
            activity: 0,
            apply_flags: Flags::default(),
            apply_child: None,
            renamed: None,
            field: None,
            field_flags: Flags::default(),
            unreadable: false,
            quick: false,
            after_key: None,
        }
    }
}

type Shared = Rc<RefCell<World>>;

struct Screen(Shared);

impl Screen {
    fn info(&self, id: WindowId) -> Option<WindowInfo> {
        let (pid, app, title) = match id {
            FORM => (100, "form.exe", "Form"),
            OTHER => (200, "other.exe", "Other work"),
            30 => (300, "cmd.exe", "secret title"),
            40 if self.0.borrow().opened => (100, "form.exe", "Results"),
            _ => return None,
        };
        Some(WindowInfo {
            id,
            pid,
            app: app.into(),
            title: title.into(),
            minimized: false,
            enabled: true,
            rect: Rect {
                x: 0,
                y: 0,
                w: 400,
                h: 300,
            },
        })
    }
}

fn acted(world: &Shared, what: String, rules: InputRules) -> Acted {
    let mut w = world.borrow_mut();
    let kind = if rules.real_input { "real" } else { "quiet" };
    w.log.push(format!("{what} {kind}"));
    // The person presses the stop shortcut during this action.
    if std::mem::take(&mut w.stop_by_key) {
        w.replies.push((0, Reply::Stop));
    }
    if let Some(file) = w.switch_off.take() {
        Config::change(&file, "agents", json!(false)).unwrap();
    }
    if std::mem::take(&mut w.stop_during_next) {
        w.stop = true;
    }
    if std::mem::take(&mut w.touch_during_next) {
        w.touched = true;
    }
    Ok("mock")
}

/// Handles: 0 edit "Name", 1 button "Apply", 2 status text.
struct Controls(Shared);

impl Elements for Controls {
    fn name(&self, handle: u32) -> Option<String> {
        match handle {
            0 => Some("Name".into()),
            1 => Some(self.0.borrow().button()),
            2 => Some(self.0.borrow().status.clone()),
            _ => None,
        }
    }
    fn press(&self, handle: u32, rules: InputRules) -> Acted {
        if handle == 1 {
            let value = self.0.borrow().value.clone();
            let mut w = self.0.borrow_mut();
            w.status = format!("applied {value}");
            w.opened = w.opens;
            drop(w);
        }
        acted(&self.0, format!("press {handle}"), rules)
    }
    fn click(
        &self,
        handle: u32,
        _: Button,
        count: u32,
        with: Modifiers,
        rules: InputRules,
    ) -> Acted {
        let held = if with.shift { " shift" } else { "" };
        acted(&self.0, format!("click {handle} x{count}{held}"), rules)
    }
    fn select_text(&self, from: u32, to: u32) -> Acted {
        acted(
            &self.0,
            format!("select {from}-{to}"),
            InputRules::default(),
        )
    }
    fn set_value(&self, handle: u32, value: &str) -> Acted {
        self.0.borrow_mut().value = value.into();
        acted(&self.0, format!("set {handle}"), InputRules::default())
    }
    fn type_text(&self, handle: Option<u32>, text: &str, rules: InputRules) -> Acted {
        self.0.borrow_mut().value.push_str(text);
        acted(&self.0, format!("type {handle:?}"), rules)
    }
    fn scroll(&self, chain: &[u32], _: Direction, _: u32, rules: InputRules) -> Acted {
        acted(&self.0, format!("scroll {chain:?}"), rules)
    }
    fn invoke(&self, handle: u32, action: &str, rules: InputRules) -> Acted {
        acted(&self.0, format!("invoke {handle} {action}"), rules)
    }
    fn reveal(&self, handle: u32) -> Option<Rect> {
        Some(Rect {
            x: 10 + 100 * handle as i32,
            y: 10,
            w: 20,
            h: 10,
        })
    }
    fn tab_to(&self, handle: u32, estimate: i32, rules: InputRules) -> Result<i32, Refusal> {
        acted(&self.0, format!("tab {handle} est={estimate}"), rules)?;
        Ok(estimate)
    }
}

struct Still;
impl Watch for Still {
    fn settle(&mut self, _: Settle, tick: &mut dyn FnMut()) -> bool {
        tick();
        true
    }
}

struct Guarding(Shared);
impl Guard for Guarding {
    fn check(&mut self) {}
}
impl Drop for Guarding {
    fn drop(&mut self) {
        self.0.borrow_mut().log.push("guard released".into());
    }
}

struct Controlling(Shared);
impl Control for Controlling {
    fn touched(&self) -> bool {
        self.0.borrow().touched
    }
    fn stop_requested(&self) -> bool {
        self.0.borrow().stop
    }
}
impl Drop for Controlling {
    fn drop(&mut self) {
        let mut w = self.0.borrow_mut();
        w.stop = false;
        w.touched = false;
    }
}

impl Platform for Screen {
    fn windows(&mut self) -> Vec<WindowInfo> {
        [FORM, OTHER, 30, 40]
            .into_iter()
            .filter_map(|id| self.info(id))
            .collect()
    }
    fn window(&mut self, id: WindowId) -> Option<WindowInfo> {
        self.info(id)
    }
    fn window_at(&mut self, (x, y): Point) -> Option<WindowId> {
        if (x, y) == (1000, 1000) {
            return Some(30);
        }
        (x >= 0 && y >= 0 && x < 400 && y < 300).then_some(FORM)
    }
    fn read(&mut self, _: WindowId) -> Result<Reading, String> {
        self.0.borrow_mut().reads += 1;
        let w = self.0.borrow();
        if w.unreadable {
            return Err("the app is not answering".into());
        }
        let part = |role, name: &str, handle: u32, actions| Node {
            role,
            name: name.into(),
            key: handle.to_string(),
            handle: Some(handle),
            actions,
            rect: Rect {
                x: 10 + 100 * handle as i32,
                y: 10,
                w: 20,
                h: 10,
            },
            ..Default::default()
        };
        let role = w.field.unwrap_or(Role::Edit);
        let mut edit = part(role, "Name", 0, Actions::VALUE);
        edit.value = Some(w.value.clone());
        edit.flags = Flags::FOCUSABLE | Flags::FOCUSED | w.field_flags;
        let mut button = Node {
            flags: Flags::FOCUSABLE | w.apply_flags,
            ..part(Role::Button, &w.button(), 1, Actions::INVOKE)
        };
        if let Some(text) = &w.apply_child {
            let mut child = part(Role::Text, text, 1, Actions::default());
            child.key = "inside".into();
            child.handle = None;
            button.children.push(child);
        }
        let mut root = Node::new(Role::Window, "Form");
        root.children = vec![
            edit,
            button,
            part(Role::Text, &w.status, 2, Actions::default()),
        ];
        if w.no_apply {
            root.children.remove(1);
        }
        Ok(Reading {
            root,
            elements: Box::new(Controls(self.0.clone())),
            truncated: false,
        })
    }
    fn popups(&mut self, _: WindowId) -> Vec<WindowId> {
        Vec::new()
    }
    fn foreground(&mut self) -> WindowId {
        self.0.borrow().foreground
    }
    fn bring_forward(&mut self, id: WindowId) -> bool {
        let mut w = self.0.borrow_mut();
        w.foreground = id;
        w.log.push(format!("forward {id}"));
        true
    }
    fn click_at(
        &mut self,
        _: WindowId,
        x: i32,
        y: i32,
        _: Button,
        _: u32,
        with: Modifiers,
        rules: InputRules,
    ) -> Acted {
        let held = if with.ctrl { " ctrl" } else { "" };
        acted(&self.0, format!("pixel {x},{y}{held}"), rules)
    }
    fn key(&mut self, _: WindowId, combo: &str, rules: InputRules) -> Acted {
        let next = self.0.borrow_mut().after_key.take();
        if let Some(next) = next {
            self.0.borrow_mut().apply = next;
        }
        acted(&self.0, format!("key {combo}"), rules)
    }
    fn gesture(&mut self, _: WindowId, gesture: &Gesture, rules: InputRules) -> Acted {
        acted(&self.0, format!("{gesture:?}"), rules)
    }
    fn capture(&mut self, _: WindowId) -> Result<Shot, String> {
        Ok(Shot {
            width: 400,
            height: 300,
            rgb: vec![128; 400 * 300 * 3],
            origin: (0, 0),
        })
    }
    fn launch(
        &mut self,
        program: &str,
        args: &[String],
        profile: Option<&Path>,
    ) -> Result<(), String> {
        let profile = profile.map_or(String::new(), |p| format!(" profile={}", p.display()));
        self.0
            .borrow_mut()
            .log
            .push(format!("launch {program} {}{profile}", args.join(" ")));
        Err("nothing to launch here".into())
    }
    fn watch(&mut self, _: u32) -> Box<dyn Watch> {
        Box::new(Still)
    }
    fn activity(&mut self, _: u32) -> Option<u64> {
        Some(self.0.borrow().activity)
    }
    fn guard(&mut self, id: WindowId) -> Box<dyn Guard> {
        self.0.borrow_mut().log.push(format!("guard {id}"));
        Box::new(Guarding(self.0.clone()))
    }
    fn guard_new_windows(&mut self) -> Box<dyn Guard> {
        Box::new(Guarding(self.0.clone()))
    }
    fn idle(&mut self) -> Duration {
        self.0.borrow().idle
    }
    fn control(&mut self, request: &ControlRequest) -> Box<dyn Control> {
        self.0.borrow_mut().log.push(format!(
            "control stop={} banner={}",
            request.stop_key,
            request.banner.is_some()
        ));
        Box::new(Controlling(self.0.clone()))
    }
    fn notify(&mut self, text: &str) {
        self.0.borrow_mut().log.push(format!("notify {text}"));
    }
    fn sleep(&mut self, _: Duration) {
        std::thread::sleep(Duration::from_millis(1));
    }
    fn secure_prompt(&mut self) -> bool {
        self.0.borrow().uac
    }
    fn wait_unchanged(&mut self, _: WindowId, timing: Settle) -> bool {
        let mut w = self.0.borrow_mut();
        w.waits.push(timing);
        !w.busy
    }
    fn running_elsewhere(&mut self, app: &str) -> bool {
        self.0.borrow().elsewhere.iter().any(|a| a == app)
    }
}

/// Records what would be shown; `clicks` are the person's clicks to report.
struct Show(Shared);

impl Presenter for Show {
    fn draw(&mut self, overlays: &[Overlay]) -> Result<(), String> {
        let kinds: Vec<String> = overlays
            .iter()
            .map(|o| {
                format!("{:?}", o.shape)
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        self.0
            .borrow_mut()
            .log
            .push(format!("draw [{}]", kinds.join(",")));
        Ok(())
    }
    fn zoom(&mut self, level: f64, centre: Option<Point>) -> Result<(), String> {
        self.0
            .borrow_mut()
            .log
            .push(format!("zoom {level} {centre:?}"));
        Ok(())
    }
    fn colours(&mut self, colours: Colours) -> Result<(), String> {
        self.0.borrow_mut().log.push(format!("colours {colours:?}"));
        Ok(())
    }
    fn speak(&mut self, text: &str) -> Result<(), String> {
        self.0.borrow_mut().log.push(format!("speak {text}"));
        Ok(())
    }
    fn chime(&mut self, chime: Chime) {
        self.0.borrow_mut().log.push(format!("chime {chime:?}"));
    }
    fn clicked_inside(&mut self, rect: Rect, _: std::time::Instant) -> bool {
        let mut w = self.0.borrow_mut();
        let hit = w.clicks.iter().position(|&(x, y)| {
            x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h
        });
        hit.map(|i| w.clicks.remove(i)).is_some()
    }
    fn reset(&mut self) {
        self.0.borrow_mut().log.push("reset".into());
    }
    fn notify(&mut self, notice: &Notice) -> Result<(), String> {
        let mut w = self.0.borrow_mut();
        w.shown = w.shown.max(notice.id);
        w.log.push(format!(
            "notice n{} {:?} {} {:?}",
            notice.id, notice.kind, notice.text, notice.options
        ));
        Ok(())
    }
    fn dismiss(&mut self, id: u64) {
        self.0.borrow_mut().log.push(format!("dismiss n{id}"));
    }
    fn panel(&mut self, panel: Option<&Panel>) -> Result<(), String> {
        let entry = match panel {
            Some(p) => format!("panel {}: {} {:?}", p.heading, p.text, p.buttons),
            None => "panel hidden".into(),
        };
        self.0.borrow_mut().log.push(entry);
        Ok(())
    }
    fn lens(&mut self, lens: Option<&comochi_core::present::Lens>) -> Result<(), String> {
        let entry = match lens {
            Some(l) => format!("lens {:?} x{}", l.source, l.factor),
            None => "lens off".into(),
        };
        self.0.borrow_mut().log.push(entry);
        Ok(())
    }
    fn questions(&mut self) -> Vec<Point> {
        std::mem::take(&mut self.0.borrow_mut().asked)
    }
    fn panel_presses(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.0.borrow_mut().presses)
    }
    fn last_click(&mut self, _: std::time::Instant) -> Option<Point> {
        self.0.borrow_mut().last_click.take()
    }
    /// A person can only answer cards that are on screen.
    fn replies(&mut self) -> Vec<(u64, Reply)> {
        let mut w = self.0.borrow_mut();
        let shown = w.shown;
        let (now, later) = std::mem::take(&mut w.replies)
            .into_iter()
            .partition(|(id, _)| *id <= shown);
        w.replies = later;
        now
    }
}

struct Mains(Shared);

impl Power for Mains {
    fn status(&mut self) -> PowerStatus {
        let w = self.0.borrow();
        PowerStatus {
            has_battery: true,
            on_battery: w.battery,
            percent: Some(w.percent),
            modern_standby: w.modern,
            has_lid: true,
        }
    }
    fn hold(&mut self, system: bool, display: bool) -> Result<(), String> {
        self.0.borrow_mut().held = (system, display);
        Ok(())
    }
    fn plan(&mut self) -> Result<String, String> {
        Ok("plan".into())
    }
    fn read(&mut self, _: &str, setting: Setting) -> Result<Values, String> {
        let w = self.0.borrow();
        Ok(match setting {
            Setting::LidAction => w.lid,
            Setting::SleepTimeout => w.sleep,
        })
    }
    fn write(&mut self, _: &str, setting: Setting, values: Values) -> Result<(), String> {
        let mut w = self.0.borrow_mut();
        match setting {
            Setting::LidAction => w.lid = values,
            Setting::SleepTimeout => w.sleep = values,
        }
        Ok(())
    }
    fn process_running(&mut self, pid: u32) -> bool {
        self.0.borrow().running.contains(&pid)
    }
    fn wake_display(&mut self) {}
}

#[derive(Default)]
struct Person {
    /// Answers given in order; refuses once they run out.
    answers: Mutex<Vec<Answer>>,
    asked: Mutex<Vec<Question>>,
    /// How long they take to answer.
    delay: Mutex<Duration>,
}

impl Person {
    fn will(&self, answers: &[Answer]) {
        *self.answers.lock().unwrap() = answers.iter().rev().copied().collect();
    }
    fn asked(&self) -> Vec<Question> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

fn build(
    home: &Path,
    world: &Shared,
    person: &Arc<Person>,
    separate: Option<Box<dyn SeparateDesktop>>,
) -> Engine {
    let dialog = person.clone();
    let prompt: Prompt = Arc::new(move |question: &Question| {
        dialog.asked.lock().unwrap().push(question.clone());
        let delay = *dialog.delay.lock().unwrap();
        std::thread::sleep(delay);
        dialog.answers.lock().unwrap().pop().unwrap_or(Answer::Deny)
    });
    Engine::new(
        Backends {
            platform: Box::new(Screen(world.clone())),
            power: Box::new(Mains(world.clone())),
            separate,
            prompt,
            presenter: Box::new(Show(world.clone())),
        },
        Setup {
            home: home.to_path_buf(),
            worker: world.try_borrow().is_ok_and(|w| w.worker),
            answer_wait: if world.try_borrow().is_ok_and(|w| w.quick) {
                Duration::from_millis(50)
            } else {
                Duration::from_secs(2)
            },
        },
    )
}

struct Rig {
    engine: Engine,
    world: Shared,
    person: Arc<Person>,
    home: PathBuf,
    next: u64,
}

impl Rig {
    fn new(name: &str, config: Value) -> Rig {
        let home = std::env::temp_dir().join(format!("comochi-e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("config.json"), config.to_string()).unwrap();
        Rig::open(home, Shared::default(), None)
    }

    fn open(home: PathBuf, world: Shared, separate: Option<Box<dyn SeparateDesktop>>) -> Rig {
        let person = Arc::new(Person::default());
        let engine = build(&home, &world, &person, separate);
        Rig {
            engine,
            world,
            person,
            home,
            next: 0,
        }
    }

    fn call_as(&mut self, session: &str, method: &str, params: Value) -> Response {
        self.next += 1;
        let response = self.engine.handle(&Request {
            id: self.next,
            session: session.into(),
            method: method.into(),
            params,
        });
        assert_eq!(response.id, self.next);
        response
    }

    fn call(&mut self, method: &str, params: Value) -> Response {
        self.call_as("a", method, params)
    }

    #[track_caller]
    fn ok(&mut self, method: &str, params: Value) -> String {
        let r = self.call(method, params);
        assert!(r.ok, "{}", r.joined_text());
        r.joined_text()
    }

    #[track_caller]
    fn fails(&mut self, method: &str, params: Value, with: &str) -> String {
        let r = self.call(method, params);
        let text = r.joined_text();
        assert!(!r.ok && text.contains(with), "wanted `{with}` in: {text}");
        text
    }

    fn log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.world.borrow_mut().log)
    }

    /// `apps` then `state` of the form, which is w1.
    fn read_form(&mut self) -> String {
        self.ok("apps", json!({}));
        self.ok("state", json!({"w": 1}))
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// No asking, with shells off so the `cmd.exe` window stands for an app that
/// is off limits.
fn allow() -> Value {
    json!({"approval": "allow", "shells": false})
}

#[test]
fn agents_switched_off_can_do_nothing_until_the_person_changes_it() {
    let mut rig = Rig::new("off", allow());
    rig.read_form();
    let file = rig.home.join("config.json");
    let agents = |on: bool| Config::change(&file, "agents", json!(on)).unwrap();
    agents(false);
    for (method, params) in [
        ("apps", json!({})),
        ("state", json!({"w": 1})),
        ("state", json!({"w": 1, "wait": 5})),
        ("look", json!({"w": 1})),
        ("act", json!({"w": 1, "steps": ["key enter"]})),
        ("assist", json!({})),
        ("do", json!({"action": "windows"})),
        ("screen", json!({})),
        ("notify", json!({"text": "hello"})),
        ("guide", json!({})),
        ("mode", json!({"set": "separate"})),
        ("desktop", json!({"command": "open"})),
        ("desktop", json!({"command": "enable"})),
    ] {
        // Calling itself the tray changes nothing.
        for session in ["a", "tray", "buddy"] {
            let reply = rig.call_as(session, method, params.clone());
            let text = reply.joined_text();
            assert!(!reply.ok && text.starts_with("off:"), "{method}: {text}");
        }
    }
    let request = Request {
        id: 1,
        session: "a".into(),
        method: "state".into(),
        params: json!({"w": 1, "wait": 5}),
    };
    let Some(Err(refused)) = rig.engine.begin_wait(&request) else {
        panic!("it waits");
    };
    assert!(refused.joined_text().starts_with("off:"));
    rig.ok("status", json!({}));
    rig.ok("mode", json!({}));
    rig.ok("awake", json!({"on": false}));
    // The person's own tools go on.
    let wish = rig
        .engine
        .wish(json!({"action": "click", "target": "Apply"}), FORM);
    assert!(wish.ok, "{}", wish.joined_text());
    agents(true);
    rig.read_form();
    // Halfway through several steps.
    rig.world.borrow_mut().switch_off = Some(file.clone());
    let steps = json!({"w": 1, "steps": ["click 2", "click 2", "click 2"], "obs": "none"});
    let text = rig.fails("act", steps, "off:");
    assert!(text.starts_with("fail 2/3"), "{text}");
}

#[test]
fn separate_calls_keep_refs_and_versions_per_session() {
    let mut rig = Rig::new("refs", allow());
    let apps = rig.ok("apps", json!({}));
    assert!(apps.contains("w1 form \"Form\""), "{apps}");
    assert!(
        apps.contains("off-limits") || apps.contains("(blocked)"),
        "{apps}"
    );
    assert!(!apps.contains("secret title"), "{apps}");
    let state = rig.ok("state", json!({"w": "w1"}));
    assert!(state.contains("button \"Apply\""), "{state}");
    let version = state
        .split("v=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();

    // One call per step, as a command-line agent would make them.
    let acted = rig.ok("act", json!({"w": 1, "steps": ["set 1 'mochi'"]}));
    assert!(acted.starts_with("ok 1/1 mock"), "{acted}");
    assert!(acted.contains("\"mochi\""), "{acted}");
    let acted = rig.ok("act", json!({"w": 1, "steps": [["click", 2]]}));
    assert!(acted.contains("applied mochi"), "{acted}");
    let delta = rig.ok("state", json!({"w": 1, "since": version}));
    assert!(delta.contains("applied mochi"), "{delta}");

    // Another agent starts from nothing and cannot use refs it never saw.
    let other = rig.call_as("b", "act", json!({"w": 1, "steps": ["click 2"]}));
    assert!(!other.ok && other.joined_text().contains("call state first"));
}

#[test]
fn takeover_shows_the_target_and_uses_real_input() {
    let mut rig = Rig::new("takeover", allow());
    rig.read_form();
    rig.log();
    rig.ok("act", json!({"w": 1, "steps": ["click 2"], "obs": "none"}));
    let log = rig.log();
    assert_eq!(
        log,
        [
            "control stop=true banner=false",
            "forward 10",
            "press 1 real"
        ],
        "{log:?}"
    );
}

#[test]
fn background_never_takes_focus_and_leaves_the_users_window_alone() {
    let mut rig = Rig::new(
        "background",
        json!({"approval": "allow", "mode": "background"}),
    );
    rig.read_form();
    rig.log();
    rig.ok(
        "act",
        json!({"w": 1, "steps": ["click 2", "key enter"], "obs": "none"}),
    );
    let log = rig.log();
    assert!(log.contains(&"guard 10".to_string()), "{log:?}");
    assert!(log.contains(&"press 1 quiet".to_string()), "{log:?}");
    assert!(
        !log.iter()
            .any(|l| l.starts_with("forward") || l.starts_with("control")),
        "{log:?}"
    );
    // The person clicks into the window the agent wants.
    rig.world.borrow_mut().foreground = FORM;
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "in_use");
    assert!(rig.log().is_empty());
}

#[test]
fn the_stop_key_holds_until_the_person_lets_the_agent_continue() {
    let mut rig = Rig::new("stop", allow());
    rig.read_form();
    rig.world.borrow_mut().stop_during_next = true;
    let text = rig.fails(
        "act",
        json!({"w": 1, "steps": ["click 2", "click 2"]}),
        "pressed Esc",
    );
    assert!(text.starts_with("fail 2/2"), "{text}");
    rig.log();
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "stopped");
    rig.fails("apps", json!({"open": "notepad"}), "stopped");
    assert!(rig.log().is_empty(), "nothing may happen while stopped");
    // Looking is still fine.
    rig.ok("state", json!({"w": 1}));

    rig.person.will(&[Answer::Deny]);
    rig.fails("mode", json!({"set": "takeover"}), "stay stopped");
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "stopped");
    rig.person.will(&[Answer::Session]);
    rig.ok("mode", json!({"set": "takeover"}));
    assert_eq!(rig.person.asked(), [Question::Resume, Question::Resume]);
    rig.ok("act", json!({"w": 1, "steps": ["click 2"]}));
}

#[test]
fn handsoff_pauses_when_the_person_touches_the_machine() {
    let mut rig = Rig::new("handsoff", allow());
    rig.read_form();
    let mode = rig.ok("mode", json!({"set": "hands-off"}));
    assert!(mode.contains("handsoff"), "{mode}");
    assert!(rig.log().iter().any(|l| l.starts_with("notify")));

    rig.world.borrow_mut().idle = Duration::from_millis(300);
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "paused");
    rig.world.borrow_mut().idle = Duration::from_secs(5);
    rig.world.borrow_mut().touch_during_next = true;
    let text = rig.fails(
        "act",
        json!({"w": 1, "steps": ["click 2", "click 2"]}),
        "paused",
    );
    assert!(text.starts_with("fail 2/2"), "{text}");
    assert!(rig
        .log()
        .contains(&"control stop=true banner=true".to_string()));
    // It resumes by itself once they stop.
    rig.ok("act", json!({"w": 1, "steps": ["click 2"]}));
}

#[test]
fn a_locked_mode_cannot_be_changed_by_an_agent() {
    let mut rig = Rig::new(
        "locked",
        json!({"approval": "allow", "mode": "background", "lock_mode": true}),
    );
    rig.fails("mode", json!({"set": "takeover"}), "locked");
    let mode = rig.ok("mode", json!({}));
    assert!(
        mode.contains("background") && mode.contains("locked"),
        "{mode}"
    );
}

#[test]
fn approval_is_asked_of_the_person_and_a_session_can_only_narrow() {
    let mut rig = Rig::new("approval", json!({"approval": "ask"}));
    rig.ok("apps", json!({}));
    rig.person.will(&[Answer::Deny]);
    rig.fails("state", json!({"w": 1}), "does not allow form.exe");
    assert_eq!(
        rig.person.asked(),
        [Question::App {
            app: "form.exe".into(),
            view_only: false
        }]
    );
    rig.person.will(&[Answer::Session]);
    let r = rig.call_as("b", "state", json!({"w": 1}));
    assert!(r.ok, "{}", r.joined_text());

    rig.call_as("c", "hello", json!({"only": ["other"]}));
    rig.call_as("c", "hello", json!({"only": ["other", "form"]}));
    let apps = rig.call_as("c", "apps", json!({})).joined_text();
    assert!(!apps.contains("form"), "{apps}");
    assert!(!rig.call_as("c", "state", json!({"w": 1})).ok);
}

#[test]
fn the_callers_own_processes_are_off_limits() {
    let mut rig = Rig::new("host", allow());
    rig.engine.introduce("a", vec![100]);
    let apps = rig.ok("apps", json!({}));
    assert!(
        apps.contains("w1 form (blocked)") || !apps.contains("Form"),
        "{apps}"
    );
}

#[test]
fn broken_settings_stop_actions_but_never_release() {
    let mut rig = Rig::new("broken", allow());
    rig.read_form();
    rig.ok("awake", json!({"on": true, "display": true}));
    std::fs::write(rig.home.join("config.json"), "{oops").unwrap();
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "config:");
    rig.fails("awake", json!({"on": true}), "config:");
    let status = rig.ok("status", json!({}));
    assert!(status.contains("config problem"), "{status}");
    rig.ok("awake", json!({"on": false}));
    assert_eq!(rig.world.borrow().held, (false, false));
}

#[test]
fn lid_needs_permission_and_denial_changes_nothing() {
    let mut rig = Rig::new("lid-deny", json!({}));
    rig.person.will(&[Answer::Deny]);
    rig.fails("awake", json!({"lid": true}), "needs the user's permission");
    let w = rig.world.borrow();
    assert_eq!(w.lid, Values { ac: 1, dc: 1 });
    assert_eq!(w.held, (false, false));
    assert!(!rig.home.join("power-journal.json").exists());
}

#[test]
fn a_plain_hold_degrades_gracefully_when_settings_are_refused() {
    let mut rig = Rig::new("plain", json!({}));
    rig.person.will(&[Answer::Deny]);
    let text = rig.ok("awake", json!({"on": true}));
    assert!(text.contains("did not allow"), "{text}");
    assert!(text.contains("may still sleep"), "{text}");
    assert_eq!(rig.world.borrow().held, (true, false));
    assert_eq!(rig.world.borrow().sleep, Values { ac: 1800, dc: 600 });
    // With the screen kept on nothing needs changing, so nothing is asked.
    rig.person.asked();
    rig.ok("awake", json!({"display": true}));
    assert!(rig.person.asked().is_empty());
}

#[test]
fn power_settings_are_put_back_unless_the_person_changed_them() {
    let mut rig = Rig::new("restore", json!({"power_settings": "allow"}));
    rig.ok("awake", json!({"lid": true, "minutes": 30}));
    {
        let w = rig.world.borrow();
        assert_eq!(w.lid, Values { ac: 0, dc: 0 });
        assert_eq!(w.sleep, Values { ac: 1800, dc: 0 });
    }
    assert!(rig.home.join("power-journal.json").exists());
    // The person picks their own battery lid action meanwhile.
    rig.world.borrow_mut().lid.dc = 2;
    rig.ok("awake", json!({"on": false}));
    let w = rig.world.borrow();
    assert_eq!(w.lid, Values { ac: 1, dc: 2 });
    assert_eq!(w.sleep, Values { ac: 1800, dc: 600 });
    assert_eq!(w.held, (false, false));
    assert!(!rig.home.join("power-journal.json").exists());
}

#[test]
fn a_crash_is_repaired_at_the_next_start() {
    let mut rig = Rig::new("crash", json!({"power_settings": "allow"}));
    rig.ok("awake", json!({"lid": true}));
    // Forget the engine without letting it clean up, as a killed process would.
    let spare = build(
        &rig.home.join("spare"),
        &Shared::default(),
        &rig.person,
        None,
    );
    std::mem::forget(std::mem::replace(&mut rig.engine, spare));
    assert_eq!(rig.world.borrow().lid, Values { ac: 0, dc: 0 });
    let _again = build(&rig.home, &rig.world, &rig.person, None);
    assert_eq!(rig.world.borrow().lid, Values { ac: 1, dc: 1 });
    assert_eq!(rig.world.borrow().sleep, Values { ac: 1800, dc: 600 });
}

#[test]
fn holds_end_with_their_process_battery_floor_or_session() {
    let mut rig = Rig::new("ends", json!({"power_settings": "allow"}));
    rig.fails("awake", json!({"pid": 5}), "no process 5");
    rig.ok("awake", json!({"pid": 777}));
    assert!(rig.engine.busy());
    rig.world.borrow_mut().running.clear();
    rig.engine.tick();
    assert!(!rig.engine.busy());
    assert_eq!(rig.world.borrow().held, (false, false));

    rig.ok("awake", json!({"floor": 20}));
    rig.world.borrow_mut().battery = true;
    rig.world.borrow_mut().percent = 15;
    rig.engine.tick();
    assert_eq!(rig.world.borrow().held, (false, false));
    assert_eq!(rig.world.borrow().sleep.dc, 600, "restored while paused");
    rig.world.borrow_mut().battery = false;
    rig.engine.tick();
    assert_eq!(rig.world.borrow().held, (true, false));
    rig.ok("awake", json!({"on": false}));

    // A client that disconnects takes its open-ended hold with it, but not one
    // that was given an end.
    rig.call_as("m", "hello", json!({"ephemeral": true}));
    rig.call_as("m", "awake", json!({"on": true}));
    rig.engine.disconnected("m");
    assert!(!rig.engine.busy());
    rig.call_as("n", "hello", json!({"ephemeral": true}));
    rig.call_as("n", "awake", json!({"minutes": 5}));
    rig.engine.disconnected("n");
    assert!(rig.engine.busy());
    rig.ok("awake", json!({"on": false, "all": true}));
    assert!(!rig.engine.busy());
}

#[derive(Default)]
struct Elsewhere {
    open: bool,
    calls: Rc<RefCell<Vec<String>>>,
}

impl SeparateDesktop for Elsewhere {
    fn open(&mut self) -> Result<String, String> {
        self.open = true;
        Ok("separate desktop starting".into())
    }
    fn close(&mut self) -> Result<String, String> {
        self.open = false;
        Ok("separate desktop closed".into())
    }
    fn show(&mut self, _: bool) -> Result<String, String> {
        Ok(String::new())
    }
    fn enable(&mut self, _: bool) -> Result<String, String> {
        Ok(String::new())
    }
    fn status(&mut self) -> String {
        if self.open { "ready" } else { "not open" }.into()
    }
    fn is_open(&mut self) -> bool {
        self.open
    }
    fn call(&mut self, request: &Request, hello: &Value) -> Response {
        self.calls
            .borrow_mut()
            .push(format!("{} {} {hello}", request.session, request.method));
        Response::ok(999, "from over there")
    }
}

#[test]
fn separate_mode_forwards_app_calls_and_keeps_power_here() {
    let home = std::env::temp_dir().join(format!("comochi-e-forward-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"approval":"allow"}"#).unwrap();
    let elsewhere = Elsewhere::default();
    let calls = elsewhere.calls.clone();
    let mut rig = Rig::open(home, Shared::default(), Some(Box::new(elsewhere)));

    rig.call("hello", json!({"only": ["notepad"]}));
    let mode = rig.ok("mode", json!({"set": "separate"}));
    assert!(mode.contains("separate desktop starting"), "{mode}");
    assert_eq!(rig.ok("apps", json!({})), "from over there");
    assert_eq!(
        rig.ok("act", json!({"w": 1, "steps": ["key a"]})),
        "from over there"
    );
    rig.ok("awake", json!({"display": true}));
    assert_eq!(rig.world.borrow().held, (true, true));
    assert_eq!(
        *calls.borrow(),
        [
            r#"a apps {"only":["notepad.exe"]}"#,
            r#"a act {"only":["notepad.exe"]}"#
        ]
    );
    assert!(rig.log().iter().all(|l| !l.starts_with("press")));

    let closed = rig.ok("mode", json!({"close": true}));
    assert!(closed.contains("takeover"), "{closed}");
    rig.ok("apps", json!({}));
    assert_eq!(calls.borrow().len(), 2);
}

#[test]
fn a_lock_added_while_running_takes_effect() {
    let mut rig = Rig::new("late-lock", allow());
    rig.ok("mode", json!({"set": "handsoff"}));
    std::fs::write(
        rig.home.join("config.json"),
        r#"{"approval":"allow","mode":"background","lock_mode":true}"#,
    )
    .unwrap();
    rig.read_form();
    rig.log();
    rig.ok("act", json!({"w": 1, "steps": ["click 2"], "obs": "none"}));
    assert!(rig.log().contains(&"press 1 quiet".to_string()));
    rig.fails("mode", json!({"set": "takeover"}), "locked");
}

#[test]
fn an_engine_starts_on_broken_settings_and_follows_them_once_fixed() {
    let mut rig = Rig::new("broken-start", allow());
    let file = rig.home.join("config.json");
    std::fs::write(&file, "{").unwrap();
    rig.engine = build(&rig.home, &rig.world, &rig.person, None);
    rig.fails("apps", json!({}), "config:");
    rig.ok("status", json!({}));
    std::fs::write(&file, r#"{"mode":"background"}"#).unwrap();
    let mode = rig.ok("mode", json!({}));
    assert!(mode.starts_with("mode background"), "{mode}");
}

#[test]
fn gestures_reach_points_inside_the_window_with_real_input_only() {
    let mut rig = Rig::new("gestures", allow());
    rig.read_form();
    rig.ok("look", json!({"w": 1}));
    rig.log();
    let text = rig.ok(
        "act",
        json!({"w": 1, "steps": [
            "drag 1 2", "scroll @100,50 down 2", "pinch 2 in 2", "swipe 1 left 50", "hold 2 2"
        ], "obs": "none"}),
    );
    assert!(text.starts_with("ok 5/5"), "{text}");
    let log = rig.log().join("\n");
    // Element centres, a picture pixel, and half the window''s width.
    for wanted in [
        "Drag { from: (20, 15), to: (120, 15), button: Left } real",
        "Wheel { at: (100, 50), direction: Down, notches: 10 } real",
        "Pinch { at: (120, 15), scale: 0.5 } real",
        "Swipe { at: (20, 15), by: (-200, 0), fingers: 1 } real",
        "Hold { at: (120, 15), millis: 2000 } real",
    ] {
        assert!(log.contains(wanted), "{wanted}\n{log}");
    }
    rig.fails("act", json!({"w": 1, "steps": ["tap @900,50"]}), "outside");

    let mut quiet = Rig::new(
        "gestures-bg",
        json!({"approval": "allow", "mode": "background"}),
    );
    quiet.read_form();
    quiet.ok("look", json!({"w": 1}));
    quiet.log();
    quiet.fails(
        "act",
        json!({"w": 1, "steps": ["drag 1 2"]}),
        "needs_foreground",
    );
    // The wheel may still be posted.
    quiet.ok(
        "act",
        json!({"w": 1, "steps": ["scroll @10,10 up"], "obs": "none"}),
    );
    let log = quiet.log().join("\n");
    assert!(!log.contains("Drag"), "{log}");
    assert!(
        log.contains("Wheel { at: (10, 10), direction: Up, notches: 5 } quiet"),
        "{log}"
    );
}

#[test]
fn tab_is_estimated_from_the_order_and_keys_repeat() {
    let mut rig = Rig::new("tabs", allow());
    rig.read_form();
    let order = rig.ok("state", json!({"w": 1, "tabs": true}));
    assert!(order.contains("Tab order"), "{order}");
    assert!(order.contains("+0 1 edit \"Name\""), "{order}");
    assert!(order.contains("+1 2 button \"Apply\""), "{order}");
    assert!(!order.contains("text"), "{order}");
    rig.log();
    let text = rig.ok(
        "act",
        json!({"w": 1, "steps": ["tab 2", "key tab*3"], "obs": "none"}),
    );
    assert!(text.starts_with("ok 2/2 tab+1,mockx3"), "{text}");
    let log = rig.log();
    assert!(log.contains(&"tab 1 est=1 real".to_string()), "{log:?}");
    assert_eq!(
        log.iter().filter(|l| *l == "key tab real").count(),
        3,
        "{log:?}"
    );
}

#[test]
fn assist_shows_tells_and_waits_for_the_person() {
    let mut rig = Rig::new("assist", allow());
    rig.read_form();
    rig.log();
    let text = rig.ok(
        "assist",
        json!({"w": 1, "steps": [
            "arrow 2 'Press Apply'", "highlight 1", "speak 'Press the Apply button'",
            "beep attention", "read 1", "zoom 2 2", "colors invert"
        ]}),
    );
    assert!(
        text.starts_with("ok 7/7 arrow,highlight,speak,beep,read,zoom,colors"),
        "{text}"
    );
    let log = rig.log();
    assert_eq!(
        log,
        [
            "speak Press the Apply button",
            "chime Attention",
            "speak Name",
            "zoom 2 Some((120, 15))",
            "colours Invert",
            "draw [Arrow,Caption,Outline]",
        ],
        "{log:?}"
    );

    // The zoom stays on while the real pointer is used: the backend maps input
    // onto the magnified screen.
    rig.ok(
        "act",
        json!({"w": 1, "steps": ["click 2 right"], "obs": "none"}),
    );
    let log = rig.log();
    assert!(log.iter().any(|l| l == "click 1 x1 real"), "{log:?}");
    assert!(!log.iter().any(|l| l.starts_with("zoom")), "{log:?}");

    // Guided: wait until the person clicks the button.
    rig.world.borrow_mut().clicks.push((500, 500));
    rig.fails(
        "assist",
        json!({"w": 1, "steps": ["wait click 2 1"]}),
        "waiting: no click there",
    );
    rig.world.borrow_mut().clicks.push((115, 12));
    let text = rig.ok("assist", json!({"w": 1, "steps": ["wait click 2 5"]}));
    assert!(text.starts_with("ok 1/1 clicked"), "{text}");

    // Each session clears its own; leaving clears too.
    rig.ok("assist", json!({"steps": ["clear"]}));
    assert!(rig.log().contains(&"draw []".to_string()));
    rig.fails("assist", json!({"steps": ["arrow 2"]}), "give w");
    rig.call_as("m", "hello", json!({"ephemeral": true}));
    rig.call_as("m", "state", json!({"w": 1}));
    rig.call_as("m", "assist", json!({"w": 1, "steps": ["spotlight w"]}));
    rig.log();
    rig.engine.disconnected("m");
    assert_eq!(rig.log(), ["draw []"]);
}

#[test]
fn a_session_that_keeps_its_drawings_loses_them_a_while_after_it_goes() {
    let mut rig = Rig::new("kept", allow());
    rig.call_as("a", "hello", json!({}));
    rig.call_as("a", "apps", json!({}));
    rig.call_as("a", "state", json!({"w": 1}));
    let drawn = rig.call_as("a", "assist", json!({"w": 1, "steps": ["arrow 2 'Here'"]}));
    assert!(drawn.ok, "{}", drawn.joined_text());
    rig.log();
    rig.engine.disconnected("a");
    let now = std::time::Instant::now();
    rig.engine.tick_at(now + std::time::Duration::from_secs(5));
    assert!(!rig.log().contains(&"draw []".to_string()), "still shown");
    rig.engine.tick_at(now + std::time::Duration::from_secs(91));
    assert!(
        rig.log().contains(&"draw []".to_string()),
        "gone after a while"
    );
    // One that comes back in time keeps them until it clears them itself.
    rig.call_as("b", "hello", json!({}));
    rig.call_as("b", "apps", json!({}));
    rig.call_as("b", "state", json!({"w": 1}));
    let drawn = rig.call_as("b", "assist", json!({"w": 1, "steps": ["arrow 2 'Here'"]}));
    assert!(drawn.ok, "{}", drawn.joined_text());
    rig.engine.disconnected("b");
    rig.call_as("b", "hello", json!({}));
    rig.log();
    rig.engine
        .tick_at(now + std::time::Duration::from_secs(200));
    assert!(!rig.log().contains(&"draw []".to_string()), "came back");
}

#[test]
fn how_long_marks_stay_is_the_persons_choice() {
    let draw = |rig: &mut Rig| {
        rig.call_as("a", "hello", json!({}));
        rig.call_as("a", "apps", json!({}));
        rig.call_as("a", "state", json!({"w": 1}));
        let drawn = rig.call_as("a", "assist", json!({"w": 1, "steps": ["arrow 2"]}));
        assert!(drawn.ok, "{}", drawn.joined_text());
        rig.log();
        rig.engine.disconnected("a");
    };
    let after = |seconds| std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let gone = "draw []".to_string();

    let mut rig = Rig::new("marks-short", json!({"marks_seconds": 5}));
    draw(&mut rig);
    rig.engine.tick_at(after(2));
    assert!(!rig.log().contains(&gone), "still shown");
    rig.engine.tick_at(after(6));
    assert!(rig.log().contains(&gone));

    // 0: they stay until the person dismisses them with Stop.
    let mut rig = Rig::new("marks-stay", json!({"marks_seconds": 0}));
    draw(&mut rig);
    rig.engine.tick_at(after(100_000));
    assert!(!rig.log().contains(&gone), "stays");
    rig.world.borrow_mut().replies.push((0, Reply::Stop));
    rig.engine.tick();
    assert!(rig.log().contains(&gone), "dismissed");
}

#[test]
fn passwords_are_never_read_aloud_and_pointing_is_not_for_background() {
    let mut quiet = Rig::new(
        "assist-bg",
        json!({"approval": "allow", "mode": "background"}),
    );
    quiet.read_form();
    quiet.fails(
        "assist",
        json!({"w": 1, "steps": ["point 2"]}),
        "needs_foreground",
    );
    quiet.ok("assist", json!({"w": 1, "steps": ["highlight 2"]}));
}

#[test]
fn notices_update_in_place_and_questions_get_answers() {
    let mut rig = Rig::new("notify", allow());
    let shown = rig.ok("notify", json!({"text": "Opening your email"}));
    assert_eq!(shown, "n1 shown");
    rig.ok(
        "notify",
        json!({"text": "Step 1 of 3", "kind": "progress", "percent": 30}),
    );
    rig.ok(
        "notify",
        json!({"text": "Step 2 of 3", "kind": "progress", "percent": 60}),
    );
    rig.ok(
        "notify",
        json!({"text": "Your letter is sent", "kind": "done"}),
    );
    let log = rig.log();
    assert_eq!(
        log,
        [
            "notice n1 Info Opening your email []",
            "notice n2 Progress Step 1 of 3 []",
            "notice n2 Progress Step 2 of 3 []",
            "notice n3 Done Your letter is sent []",
            "dismiss n2",
        ],
        "{log:?}"
    );

    rig.world
        .borrow_mut()
        .replies
        .push((4, Reply::Chose("Yes, send it".into())));
    let answer = rig.ok(
        "notify",
        json!({"text": "Send the letter to Anna?", "options": ["Yes, send it", "No"]}),
    );
    assert_eq!(answer, "n4 answer: Yes, send it");
    let waiting = rig.fails(
        "notify",
        json!({"text": "Which photo?", "options": ["Left", "Right"]}),
        "waiting: n5",
    );
    assert!(waiting.contains("id 5"), "{waiting}");
    rig.fails("notify", json!({"id": 5}), "waiting");
    rig.world
        .borrow_mut()
        .replies
        .push((5, Reply::Chose("Left".into())));
    assert_eq!(rig.ok("notify", json!({"id": 5})), "n5 answer: Left");
    let recent = rig.ok("notify", json!({}));
    assert!(
        recent.contains("n4 ask \"Send the letter to Anna?\" - answer: Yes, send it"),
        "{recent}"
    );

    for (bad, why) in [
        (json!({"text": "x", "kind": "ask"}), "options"),
        (
            json!({"text": "x", "kind": "info", "options": ["a"]}),
            "for kind ask",
        ),
        (json!({"text": "x", "kind": "shout"}), "kind is"),
        (json!({"id": 99}), "no notice"),
    ] {
        rig.fails("notify", bad, why);
    }
}

#[test]
fn stop_on_a_card_and_windows_permission_prompts_hold_the_agent() {
    let mut rig = Rig::new("notify-stop", allow());
    rig.read_form();
    rig.ok("notify", json!({"text": "Working", "kind": "progress"}));
    rig.world.borrow_mut().replies.push((1, Reply::Stop));
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "stopped");

    let mut rig = Rig::new("notify-uac", allow());
    rig.read_form();
    rig.world.borrow_mut().uac = true;
    rig.engine.tick();
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "uac:");
    let log = rig.log();
    assert!(
        log.iter()
            .any(|l| l.starts_with("notice n1 Attention Windows is asking for permission")),
        "{log:?}"
    );
    rig.engine.tick();
    assert!(
        !rig.log().iter().any(|l| l.starts_with("notice")),
        "shown once"
    );
    rig.world.borrow_mut().uac = false;
    rig.engine.tick();
    assert_eq!(rig.log(), ["dismiss n1"]);
    rig.ok("act", json!({"w": 1, "steps": ["click 2"], "obs": "none"}));

    // The agent says what the coming prompt is for; the notice carries it.
    rig.ok(
        "notify",
        json!({"text": "Installing Paint.NET needs your permission", "kind": "attention"}),
    );
    rig.log();
    rig.world.borrow_mut().uac = true;
    rig.engine.tick();
    let log = rig.log();
    assert!(
        log.iter()
            .any(|l| l.contains("Your assistant said: Installing Paint.NET")),
        "{log:?}"
    );
}

#[test]
fn the_stop_shortcut_ends_a_batch_already_running() {
    let mut rig = Rig::new("notify-midway", allow());
    rig.read_form();
    rig.world.borrow_mut().stop_by_key = true;
    let text = rig.fails(
        "act",
        json!({"w": 1, "steps": ["click 2", "click 2", "click 2"], "obs": "none"}),
        "stopped",
    );
    assert!(text.starts_with("fail 2/3"), "{text}");
    let actions = rig
        .log()
        .iter()
        .filter(|l| l.ends_with(" quiet") || l.ends_with(" real"))
        .count();
    assert_eq!(actions, 1, "only the first step ran");
}

#[test]
fn a_departed_agent_leaves_no_cards_waiting() {
    let mut rig = Rig::new("notify-gone", allow());
    rig.call_as("m", "hello", json!({"ephemeral": true}));
    rig.call_as(
        "m",
        "notify",
        json!({"text": "Working", "kind": "progress"}),
    );
    rig.call_as("m", "notify", json!({"text": "Noted"}));
    rig.log();
    rig.engine.disconnected("m");
    assert_eq!(rig.log(), ["dismiss n1"]);
}

#[test]
fn elements_are_found_by_name_without_reading_the_window_first() {
    let mut rig = Rig::new("find", allow());
    rig.ok("apps", json!({}));
    // No state call: the names are looked up when each step runs.
    let text = rig.ok(
        "act",
        json!({"w": 1, "steps": ["set edit:Name 'Ann'", "click \"Apply\""]}),
    );
    assert!(text.starts_with("ok 2/2"), "{text}");
    assert!(
        !text.contains('\n'),
        "nothing to compare with, so nothing more: {text}"
    );
    assert_eq!(rig.world.borrow().status, "applied Ann");
    // Mistakes say what is there.
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["click Print"]}),
        "click Print: not_found",
    );
    // A ref still needs a read first; a name never does.
    let mut fresh = Rig::new("find-refs", allow());
    fresh.ok("apps", json!({}));
    fresh.fails(
        "act",
        json!({"w": 1, "steps": ["click 2"]}),
        "call state first",
    );
    // Assist takes names too.
    let shown = rig.ok(
        "assist",
        json!({"w": 1, "steps": ["arrow button:Apply 'Press here'"]}),
    );
    assert!(shown.starts_with("ok 1/1"), "{shown}");
    // Something already gone counts as gone.
    rig.ok(
        "act",
        json!({"w": 1, "steps": ["wait gone \"Not here\""], "obs": "none"}),
    );
}

#[test]
fn a_guide_waits_for_the_person_and_helps_when_they_go_wrong() {
    let mut rig = Rig::new("guide", allow());
    rig.ok("apps", json!({}));
    let started = rig.ok(
        "guide",
        json!({"w": 1, "title": "Saving", "speak": true, "steps": [
            "edit:Name 'Type your name in the box' done:typed",
            "button:Apply 'Press Apply to keep it'",
            "w 'Look at the message at the bottom, then press Done' done:next"
        ]}),
    );
    assert!(started.starts_with("g1 started: step 1 of 3"), "{started}");
    let log = rig.log();
    assert!(
        log.iter()
            .any(|l| l
                .starts_with("panel CoMochi \u{00B7} Saving \u{00B7} Step 1 of 3: Type your name")),
        "{log:?}"
    );
    assert!(
        log.iter().any(|l| l == "speak Type your name in the box"),
        "{log:?}"
    );
    // The person types; the guide notices on its own.
    rig.world.borrow_mut().value = "Ann".into();
    let news = rig.ok("guide", json!({"id": 1, "wait": 5}));
    assert!(
        news.starts_with("g1 step 2/3 waiting: \"Press Apply"),
        "{news}"
    );
    // A click beside the button gets a gentle word, not a step forward.
    rig.world.borrow_mut().clicks.push((5, 5));
    rig.world.borrow_mut().last_click = Some((5, 5));
    rig.engine.drive_guide();
    let log = rig.log();
    assert!(log.iter().any(|l| l.contains("Not that one.")), "{log:?}");
    // "I'm lost" reaches the agent once.
    rig.world.borrow_mut().presses.push(2);
    let news = rig.ok("guide", json!({"id": 1, "wait": 2}));
    assert!(news.contains("I'm lost"), "{news}");
    assert!(!rig.ok("guide", json!({"id": 1})).contains("I'm lost"));
    // "Do it for me" presses Apply under the usual rules.
    rig.world.borrow_mut().presses.push(1);
    let news = rig.ok("guide", json!({"id": 1, "wait": 2}));
    assert!(news.starts_with("g1 step 3/3"), "{news}");
    assert_eq!(rig.world.borrow().status, "applied Ann");
    // Done, next.
    rig.world.borrow_mut().presses.push(0);
    let news = rig.ok("guide", json!({"id": 1, "wait": 2}));
    assert_eq!(news, "g1 done: the user finished all 3 steps");
    assert!(rig.log().iter().any(|l| l.contains("All done")));
}

#[test]
fn a_guide_does_its_first_steps_and_leaves_the_rest_to_the_person() {
    let mut rig = Rig::new("guide-auto", allow());
    rig.ok("apps", json!({}));
    rig.ok(
        "guide",
        json!({"w": 1, "auto": 1, "end": "Your name is kept.", "steps": [
            ["edit:Name", "Type your name", "typed", ["type edit:Name 'Ann'"]],
            "button:Apply 'Press Apply'"
        ]}),
    );
    let log = rig.log();
    assert!(
        log.iter().any(|l| l.contains("I am doing this one")),
        "{log:?}"
    );
    // It waits a moment, so the person can follow, then does the first.
    assert_eq!(rig.world.borrow().value, "");
    let news = rig.ok("guide", json!({"id": 1, "wait": 5}));
    assert!(news.starts_with("g1 step 2/2"), "{news}");
    assert_eq!(rig.world.borrow().value, "Ann");
    // The second is the person's: nothing presses it.
    let news = rig.ok("guide", json!({"id": 1, "wait": 4}));
    assert!(news.starts_with("g1 step 2/2"), "{news}");
    // Again, Do it for me, I'm lost, Next, Stop.
    rig.world.borrow_mut().presses.push(1);
    assert!(rig
        .ok("guide", json!({"id": 1, "wait": 2}))
        .contains("done"));
    assert!(rig.log().iter().any(|l| l.contains("Your name is kept.")));
    rig.ok("guide", json!({"w": 1, "steps": ["Apply 'Press Apply'"]}));
    rig.world.borrow_mut().presses.push(4);
    let news = rig.ok("guide", json!({"id": 2, "wait": 2}));
    assert!(news.contains("stopped at step 1: the user stopped it"));
}

#[test]
fn a_press_with_the_keyboard_moves_a_guide_on_too() {
    type Change = fn(&mut World);
    let changes: [(&str, Change, bool); 4] = [
        ("selected", |w| w.apply_flags = Flags::SELECTED, true),
        ("gone", |w| w.no_apply = true, true),
        ("greyed", |w| w.apply_flags = Flags::DISABLED, true),
        ("elsewhere", |w| w.value = "Ann".into(), false),
    ];
    for (name, change, moves) in changes {
        let mut rig = Rig::new(&format!("guide-keys-{name}"), allow());
        rig.ok("apps", json!({}));
        rig.ok("guide", json!({"w": 1, "steps": ["Apply 'Press Apply'"]}));
        change(&mut rig.world.borrow_mut());
        rig.world.borrow_mut().activity += 1;
        let news = rig.ok("guide", json!({"id": 1, "wait": 3}));
        assert_eq!(news.contains("done"), moves, "{name}: {news}");
    }
    // Scrolled away, the next step's control is not there either.
    let mut rig = Rig::new("guide-keys-scrolled", allow());
    rig.ok("apps", json!({}));
    rig.ok(
        "guide",
        json!({"w": 1, "alone": true, "steps": ["Apply 'Press Apply'", "Later 'Press Later'"]}),
    );
    rig.world.borrow_mut().no_apply = true;
    rig.world.borrow_mut().activity += 1;
    let news = rig.ok("guide", json!({"id": 1, "wait": 3}));
    assert!(news.starts_with("g1 step 1/2"), "{news}");
    // With nobody to tell there is no "I'm lost": Again, Do it, Next, Stop.
    rig.world.borrow_mut().presses.push(2);
    let news = rig.ok("guide", json!({"id": 1, "wait": 2}));
    assert!(news.starts_with("g1 step 2/2"), "{news}");
}

#[test]
fn what_a_page_asks_can_be_answered_and_sending_is_asked_about() {
    let mut rig = Rig::new("page", allow());
    rig.world.borrow_mut().apply = "Send".into();
    let windows = rig.ok("page", json!({}));
    assert!(windows.contains("\"w\":1"), "{windows}");
    let page: Value = serde_json::from_str(&rig.ok("page", json!({"w": 1}))).unwrap();
    assert_eq!(page["ask"][0]["label"], "Name");
    assert_eq!(page["ends"][0]["name"], "Send");
    let (name, send) = (&page["ask"][0]["r"], &page["ends"][0]["r"]);
    rig.ok("act", json!({"w": 1, "steps": [["set", name, "Ann"]]}));
    let page: Value = serde_json::from_str(&rig.ok("page", json!({"w": 1}))).unwrap();
    assert_eq!(page["ask"][0]["value"], "Ann");
    rig.fails(
        "act",
        json!({"w": 1, "steps": [["click", send]]}),
        "said no",
    );
}

#[test]
fn a_guide_that_does_a_step_still_asks_before_sending() {
    for (answer, end) in [
        (Answer::Session, "done"),
        (Answer::Deny, "the user said no"),
    ] {
        let mut rig = Rig::new(&format!("guide-asks-{answer:?}"), allow());
        rig.world.borrow_mut().apply = "Send".into();
        rig.person.will(&[answer]);
        rig.ok("apps", json!({}));
        rig.ok(
            "guide",
            json!({"w": 1, "auto": 1, "steps": ["button:Send 'Press Send'"]}),
        );
        let news = rig.ok("guide", json!({"id": 1, "wait": 8}));
        assert!(news.contains(end), "{news}");
        assert_eq!(rig.person.asked().len(), 1);
        let pressed = rig.log().iter().any(|l| l.starts_with("press"));
        assert_eq!(pressed, answer == Answer::Session);
    }
}

#[test]
fn the_stop_key_and_a_departing_agent_end_a_guide() {
    let mut rig = Rig::new("guide-stop", allow());
    rig.ok("apps", json!({}));
    rig.ok("guide", json!({"w": 1, "steps": ["Apply 'Press Apply'"]}));
    rig.world.borrow_mut().replies.push((0, Reply::Stop));
    let news = rig.ok("guide", json!({"id": 1, "wait": 1}));
    assert!(
        news.contains("stopped at step 1: the user stopped it"),
        "{news}"
    );
    assert!(rig.log().iter().any(|l| l == "panel hidden"));
    // A missing first control is refused at once.
    let mut rig = Rig::new("guide-missing", allow());
    rig.ok("apps", json!({}));
    rig.fails(
        "guide",
        json!({"w": 1, "steps": ["Print 'Press Print'"]}),
        "step 1: not_found",
    );
    // An agent that disconnects takes its guide with it.
    rig.call_as("m", "hello", json!({"ephemeral": true}));
    rig.call_as(
        "m",
        "guide",
        json!({"w": 1, "steps": ["Apply 'Press Apply'"]}),
    );
    rig.log();
    rig.engine.disconnected("m");
    assert!(rig.log().iter().any(|l| l == "panel hidden"));
}

#[test]
fn less_to_look_at_bigger_controls_and_plain_words() {
    let mut rig = Rig::new("plain", allow());
    rig.ok("apps", json!({}));
    let text = rig.ok(
        "assist",
        json!({"w": 1, "steps": [
            "focus edit:Name button:Apply",
            "enlarge Apply 3",
            "explain button:Apply 'Press this to keep what you typed.'"
        ]}),
    );
    assert!(text.starts_with("ok 3/3"), "{text}");
    let log = rig.log();
    assert!(
        log.iter()
            .any(|l| l.starts_with("lens Some(") && l.ends_with("x3")),
        "{log:?}"
    );
    assert!(
        log.iter()
            .any(|l| l.contains("Focus") && l.contains("Explain")),
        "{log:?}"
    );
    rig.ok("assist", json!({"w": 1, "steps": ["enlarge off"]}));
    assert!(rig.log().iter().any(|l| l == "lens off"));
    // The lens can follow keyboard focus, with no window.
    rig.ok("assist", json!({"steps": ["enlarge focus 2"]}));
    assert!(rig.log().iter().any(|l| l == "lens None x2"));
}

#[test]
fn what_is_this_reaches_the_next_agent_call() {
    let mut rig = Rig::new("asked", allow());
    rig.ok("apps", json!({}));
    // Over the Apply button.
    rig.world.borrow_mut().asked.push((115, 15));
    let reply = rig.ok("apps", json!({}));
    assert!(
        reply.contains("what's this?") && reply.contains("2 button") && reply.contains("Apply"),
        "{reply}"
    );
    // Once only.
    assert!(!rig.ok("apps", json!({})).contains("what's this?"));
    // Over an off-limits window: nothing of it, not even its number.
    rig.world.borrow_mut().asked.push((1000, 1000));
    let reply = rig.ok("apps", json!({}));
    assert!(reply.contains("over a window you may not read"), "{reply}");
    assert!(
        !reply.contains("secret") && !reply.contains("w3"),
        "{reply}"
    );
}

#[test]
fn typing_and_pasting_wait_until_the_app_shows_them() {
    let mut rig = Rig::new("catch-up", allow());
    rig.read_form();
    let long = "x".repeat(600);
    let text = rig.ok(
        "act",
        json!({"w": 1, "steps": [format!("type 1 '{long}'"), "key ctrl+v", "key enter"], "obs": "none"}),
    );
    assert!(text.starts_with("ok 3/3 mock,mock,mock"), "{text}");
    let waits = std::mem::take(&mut rig.world.borrow_mut().waits);
    // One wait for the typing, scaled to its length within the batch's time,
    // one for the paste, none for Enter.
    assert_eq!(waits.len(), 2, "{waits:?}");
    assert!(waits[0].maximum > Duration::from_secs(20), "{waits:?}");
    assert!(waits[0].minimum >= Duration::from_secs(1), "{waits:?}");
    assert_eq!(waits[1].maximum, Duration::from_secs(4));

    // Still changing at the end: done, but said so.
    rig.world.borrow_mut().busy = true;
    let text = rig.ok(
        "act",
        json!({"w": 1, "steps": ["type 1 'more'"], "obs": "none"}),
    );
    assert!(text.starts_with("ok 1/1 mock-busy"), "{text}");
}

#[test]
fn a_batch_has_a_time_limit_the_caller_may_raise() {
    let mut rig = Rig::new("limit", allow());
    rig.read_form();
    for bad in [json!(3), json!(700), json!("soon")] {
        rig.fails(
            "act",
            json!({"w": 1, "steps": ["click 1"], "limit": bad}),
            "limit is whole seconds from 5 to 600",
        );
    }
    let long = "x".repeat(2000);
    rig.ok(
        "act",
        json!({"w": 1, "steps": [format!("type 1 '{long}'")], "limit": 120, "obs": "none"}),
    );
    let waits = std::mem::take(&mut rig.world.borrow_mut().waits);
    // 1 s + 40 ms a character, up to 90 s, now that the batch has two minutes.
    assert_eq!(waits[0].maximum, Duration::from_secs(81));

    // A drawing that cannot finish in time is not started.
    rig.ok("look", json!({"w": 1}));
    let zigzag: Vec<String> = (0..60)
        .map(|i| {
            if i % 2 == 0 {
                "@0,0".into()
            } else {
                "@399,299".into()
            }
        })
        .collect();
    let text = rig.fails(
        "act",
        json!({"w": 1, "steps": [format!("draw {}", zigzag.join(" "))], "limit": 5}),
        "too_long",
    );
    assert!(text.contains("not started"), "{text}");
    assert!(!rig.log().iter().any(|l| l.starts_with("Draw")));
}

#[test]
fn text_can_be_selected_clicked_with_keys_held_and_shown() {
    let mut rig = Rig::new("select", allow());
    rig.read_form();
    rig.ok("look", json!({"w": 1}));
    rig.log();
    let text = rig.ok(
        "act",
        json!({"w": 1, "steps": ["select 1 3", "click 2 shift", "click @50,40 ctrl", "scroll 3 0"], "obs": "none"}),
    );
    assert!(text.starts_with("ok 4/4 mock,mock,mock,shown"), "{text}");
    let log = rig.log().join("\n");
    for wanted in [
        "select 0-2",
        "click 1 x1 shift real",
        "pixel 50,40 ctrl real",
    ] {
        assert!(log.contains(wanted), "{wanted}\n{log}");
    }
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["scroll @10,10 0"]}),
        "give its ref",
    );

    // Held keys need the real keyboard.
    let mut quiet = Rig::new(
        "select-bg",
        json!({"approval": "allow", "mode": "background"}),
    );
    quiet.read_form();
    quiet.fails(
        "act",
        json!({"w": 1, "steps": ["click 2 shift"]}),
        "needs_foreground",
    );
}

#[test]
fn programs_take_only_safe_arguments() {
    let mut rig = Rig::new("open-args", allow());
    rig.fails(
        "apps",
        json!({"open": "calc", "args": ["1+1"]}),
        "calc.exe takes no arguments",
    );
    rig.fails(
        "apps",
        json!({"open": "msedge", "args": ["--gpu-launcher=calc.exe"]}),
        "denied",
    );
    rig.fails(
        "apps",
        json!({"open": "msedge", "args": "x"}),
        "list of strings",
    );
    rig.fails(
        "apps",
        json!({"args": ["--inprivate"]}),
        "args go with open",
    );
    assert!(!rig.log().iter().any(|l| l.starts_with("launch")));
    // The fake cannot start anything, but the request reached it whole.
    rig.call(
        "apps",
        json!({"open": "msedge", "args": ["--inprivate", "https://example.com"]}),
    );
    let log = rig.log().join("\n");
    assert!(
        log.contains("launch msedge.exe --inprivate https://example.com"),
        "{log}"
    );
    assert!(!log.contains("profile="), "{log}");
}

#[test]
fn on_the_separate_desktop_apps_are_kept_apart_from_the_persons() {
    let home = std::env::temp_dir().join(format!("comochi-e-apart-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), allow().to_string()).unwrap();
    let world = Shared::default();
    {
        let mut w = world.borrow_mut();
        w.worker = true;
        w.elsewhere = vec!["notepad.exe".into(), "msedge.exe".into()];
    }
    let mut rig = Rig::open(home.clone(), world, None);
    // A browser gets a profile of its own, so it starts here, not there.
    rig.call("apps", json!({"open": "msedge", "args": ["--inprivate"]}));
    let log = rig.log().join("\n");
    let profile = home.join("separate").join("profiles").join("msedge");
    assert!(
        log.contains(&format!("profile={}", profile.display())),
        "{log}"
    );
    assert!(profile.is_dir());
    // An app that runs once per user and is open over there is refused.
    rig.fails("apps", json!({"open": "notepad"}), "runs once per user");
    assert!(!rig.log().iter().any(|l| l.contains("notepad")));
}

#[test]
fn the_separate_desktop_is_open_by_default() {
    let folder = std::env::temp_dir().join(format!("comochi-e-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    // Strict settings on the person's desktop: apps are asked about and File
    // Explorer cannot be driven.
    std::fs::write(
        folder.join("config.json"),
        r#"{"approval": "ask", "launchers": false}"#,
    )
    .unwrap();
    let mut desk = Rig::open(folder.clone(), Shared::default(), None);
    desk.person.will(&[Answer::Session]);
    let text = desk.fails(
        "apps",
        json!({"open": "explorer", "args": [folder.to_string_lossy()]}),
        "can start other programs",
    );
    assert!(text.contains("view only"), "{text}");
    drop(desk);

    // The same settings on the separate desktop: nothing is asked, and File
    // Explorer may be started with a folder and driven.
    let home = std::env::temp_dir().join(format!("comochi-e-open2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), "{}").unwrap();
    let world = Shared::default();
    world.borrow_mut().worker = true;
    let mut rig = Rig::open(home.clone(), world, None);
    rig.call(
        "apps",
        json!({"open": "explorer", "args": [home.to_string_lossy()]}),
    );
    rig.call("apps", json!({"open": "msedge"}));
    assert!(rig.person.asked().is_empty());
    let log = rig.log().join("\n");
    assert!(log.contains("launch explorer.exe"), "{log}");
    assert!(log.contains("launch msedge.exe"), "{log}");
    // The never list holds there too.
    rig.fails("apps", json!({"open": "consent"}), "off limits");

    // The person can close it again.
    std::fs::write(
        home.join("config.json"),
        r#"{"separate": {"approval": "ask", "launchers": false}}"#,
    )
    .unwrap();
    rig.fails(
        "apps",
        json!({"open": "explorer"}),
        "can start other programs",
    );
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn with_no_settings_everything_but_the_never_list_is_open() {
    let mut rig = Rig::new("defaults", json!({}));
    // Shells and launchers too, with nothing asked.
    let apps = rig.ok("apps", json!({}));
    assert!(apps.contains("cmd \"secret title\""), "{apps}");
    rig.ok("state", json!({"w": 3}));
    rig.call("apps", json!({"open": "explorer"}));
    rig.call("apps", json!({"open": "cmd"}));
    assert!(rig.person.asked().is_empty());
    let log = rig.log().join(
        "
",
    );
    assert!(log.contains("launch explorer.exe"), "{log}");
    assert!(log.contains("launch cmd.exe"), "{log}");
    // The never list holds.
    rig.fails("apps", json!({"open": "mochid"}), "off limits");
    rig.fails("apps", json!({"open": "consent"}), "off limits");
}

#[test]
fn filling_in_a_form_by_name_reads_the_window_once() {
    let mut rig = Rig::new("fill", json!({}));
    rig.ok("apps", json!({}));
    let steps = json!([
        "set edit:Name 'a'",
        "set edit:Name 'b'",
        "set edit:Name 'c'"
    ]);
    rig.ok("act", json!({"w": 1, "steps": steps}));
    assert_eq!(rig.world.borrow().value, "c");
    assert_eq!(rig.world.borrow().reads, 1);
    // Pressing something can change anything, so names after it are read anew.
    rig.world.borrow_mut().reads = 0;
    let steps = json!(["set edit:Name 'a'", "click Apply", "set edit:Name 'b'"]);
    rig.ok("act", json!({"w": 1, "steps": steps, "obs": "none"}));
    // One more at the end, for the person's receipt.
    assert_eq!(rig.world.borrow().reads, 3);
}

#[test]
fn optional_steps_are_skipped_only_when_there_is_nothing_to_act_on() {
    let mut rig = Rig::new("try", json!({}));
    rig.read_form();
    let steps = json!(["try click 'Accept all'", "set edit:Name 'x'"]);
    let text = rig.ok("act", json!({"w": 1, "steps": steps}));
    assert!(text.starts_with("ok 2/2 skipped,mock"), "{text}");
    // The same step, not optional, stops the batch.
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["click 'Accept all'", "set edit:Name 'y'"]}),
        "not_found",
    );
    assert_eq!(rig.world.borrow().value, "x");
    // A name that almost fits is not quietly passed over as someone else.
    let text = rig.ok("act", json!({"w": 1, "steps": [["try", "click", "Appl"]]}));
    assert!(text.contains("skipped"), "{text}");
    assert!(!rig.log().iter().any(|l| l.starts_with("press")));
    // Stopping still stops.
    rig.world.borrow_mut().stop_during_next = true;
    let steps = json!(["click Apply", "try click Apply"]);
    let text = rig.fails("act", json!({"w": 1, "steps": steps}), "stopped");
    assert!(text.starts_with("fail 2/2"), "{text}");
}

#[test]
fn waiting_for_a_control_ends_when_it_can_be_used() {
    let mut rig = Rig::new("for", json!({}));
    rig.read_form();
    rig.ok("act", json!({"w": 1, "steps": ["wait for button:Apply 1"]}));
    rig.world.borrow_mut().no_apply = true;
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["wait for button:Apply 1"]}),
        "timeout",
    );
}

#[test]
fn a_window_that_opens_is_named_and_with_follow_read() {
    let mut rig = Rig::new("follow", json!({}));
    rig.read_form();
    rig.world.borrow_mut().opens = true;
    let text = rig.ok("act", json!({"w": 1, "steps": ["click Apply"]}));
    assert!(text.contains("\nopened w"), "{text}");
    assert!(text.contains("\"Results\""), "{text}");
    assert_eq!(text.matches("edit \"Name\"").count(), 0, "{text}");

    rig.world.borrow_mut().opened = false;
    let text = rig.ok(
        "act",
        json!({"w": 1, "steps": ["click Apply"], "follow": true}),
    );
    assert!(text.contains("edit \"Name\""), "{text}");
}

impl Rig {
    /// Starts a waiting `state`, as the daemon does.
    fn wait(&mut self, params: Value) -> comochi_core::engine::Waiting {
        self.next += 1;
        let request = Request {
            id: self.next,
            session: "a".into(),
            method: "state".into(),
            params,
        };
        match self.engine.begin_wait(&request) {
            Some(Ok(wait)) => wait,
            Some(Err(e)) => panic!("{}", e.joined_text()),
            None => panic!("not a waiting call"),
        }
    }

    /// Polls until there is an answer, for up to three seconds.
    fn answer(&mut self, wait: &mut comochi_core::engine::Waiting) -> Response {
        for _ in 0..300 {
            if let Some(response) = self.engine.poll_wait(wait) {
                return response;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no answer");
    }
}

#[test]
fn waiting_for_a_change_answers_with_it_and_holds_up_nobody() {
    let mut rig = Rig::new("wait", json!({}));
    rig.read_form();
    let mut wait = rig.wait(json!({"w": 1, "wait": 20}));
    assert!(rig.engine.poll_wait(&mut wait).is_none());
    // Others are served meanwhile, and nothing is read while nothing happens.
    rig.call_as("b", "apps", json!({}));
    let reads = rig.world.borrow().reads;
    for _ in 0..20 {
        assert!(rig.engine.poll_wait(&mut wait).is_none());
    }
    assert_eq!(rig.world.borrow().reads, reads);
    {
        let mut w = rig.world.borrow_mut();
        w.status = "3 new messages".into();
        w.activity += 1;
    }
    let text = rig.answer(&mut wait).joined_text();
    assert!(text.contains("~ 3 text \"3 new messages\""), "{text}");

    // A change from before the call, that the caller has not seen, counts.
    rig.world.borrow_mut().status = "changed meanwhile".into();
    let mut wait = rig.wait(json!({"w": 1, "wait": 20}));
    let text = rig.answer(&mut wait).joined_text();
    assert!(text.contains("changed meanwhile"), "{text}");
}

#[test]
fn waiting_ends_with_the_text_the_time_or_a_refusal() {
    let mut rig = Rig::new("wait-end", json!({}));
    rig.read_form();
    let mut wait = rig.wait(json!({"w": 1, "wait": 1, "q": "Saved"}));
    let response = rig.answer(&mut wait);
    assert!(response.ok, "{}", response.joined_text());
    assert!(response.joined_text().contains("nothing here contains"));

    let mut wait = rig.wait(json!({"w": 1, "wait": 20, "q": "Saved"}));
    rig.world.borrow_mut().status = "Saved to disk".into();
    rig.world.borrow_mut().activity += 1;
    assert!(rig
        .answer(&mut wait)
        .joined_text()
        .contains("Saved to disk"));

    // The person takes the app away while the agent waits.
    let mut wait = rig.wait(json!({"w": 1, "wait": 20}));
    std::fs::write(
        rig.home.join("policy.json"),
        r#"{"apps": {"form.exe": "deny"}}"#,
    )
    .unwrap();
    rig.world.borrow_mut().activity += 1;
    let response = rig.answer(&mut wait);
    assert!(!response.ok && response.joined_text().contains("denied"));
}

#[test]
fn the_end_of_a_long_sentence_reaches_the_assistant() {
    let mut rig = Rig::new("long", allow());
    rig.world.borrow_mut().foreground = FORM;
    let end = "without any spaces";
    rig.world.borrow_mut().status = format!("{} {end}", "The number shall be given".repeat(6));
    let text = rig.ok("screen", json!({}));
    assert!(text.contains(end), "{text}");
    rig.world.borrow_mut().value = format!("{} {end}", "a long answer".repeat(8));
    rig.world.borrow_mut().activity += 1;
    let text = rig.ok("screen", json!({}));
    assert!(
        text.lines().any(|l| l.contains("edit") && l.contains(end)),
        "{text}"
    );
}

#[test]
fn plain_words_do_things_and_show_what_is_there_now() {
    let mut rig = Rig::new("plain", allow());
    rig.world.borrow_mut().foreground = FORM;
    let text = rig.ok("screen", json!({}));
    assert!(text.starts_with("w1 form \"Form\""), "{text}");
    assert!(text.contains("[1] edit \"Name\" (focused)"), "{text}");
    assert!(text.contains("[2] button \"Apply\"") && text.contains("- waiting"));

    let said = "fill name with Ada, then click the apply button";
    let text = rig.ok("do", json!({"text": said}));
    assert!(text.contains("\"Name\" is now \"Ada\"."), "{text}");
    assert!(text.contains("Clicked \"Apply\"."), "{text}");
    assert!(text.contains("- applied Ada"), "{text}");
    // The structured form, with the slips small models make.
    rig.ok("do", json!({"action": "Fill", "target": 1, "text": "Bo"}));
    let text = rig.ok("do", json!({"action": "click", "target": "[2]"}));
    assert!(text.contains("- applied Bo"), "{text}");
    rig.log();
    rig.ok("do", json!({"action": "press", "target": "control s"}));
    assert!(rig.log().iter().any(|l| l == "key ctrl+s real"));
    let text = rig.ok("do", json!({"text": "what windows are open"}));
    assert!(
        text.contains("w2") && !text.contains("secret title"),
        "{text}"
    );
    let text = rig.ok("screen", json!({"find": "APP"}));
    assert!(text.contains("Apply") && !text.contains("Name"), "{text}");
}

#[test]
fn plain_mistakes_say_what_to_do_instead() {
    let mut rig = Rig::new("plain-wrong", allow());
    rig.world.borrow_mut().foreground = FORM;
    rig.fails(
        "do",
        json!({"action": "click", "target": "Aply"}),
        "Did you mean [2] button \"Apply\"?\nNext: the same with target=2",
    );
    rig.fails(
        "do",
        json!({"action": "click"}),
        "Next: do action=click target=",
    );
    rig.fails("do", json!({"action": "fly"}), "one of click, type");
    rig.fails("do", json!({"text": "make tea"}), "Next: ");
    rig.fails("screen", json!({"window": "Excel"}), "Open windows:\nw");
    // What was done before a mistake is said too.
    let e = rig.fails(
        "do",
        json!({"text": "fill Name with x then click Nope"}),
        "Then it stopped: ",
    );
    assert!(e.contains("is now \"x\""), "{e}");
    // The rules of `act` still hold.
    rig.world.borrow_mut().stop_during_next = true;
    rig.call("do", json!({"text": "click Apply"}));
    rig.fails("do", json!({"text": "click Apply"}), "stop");
}

#[test]
fn a_press_that_cannot_be_undone_asks_the_person_each_time() {
    let mut rig = Rig::new("plain-risky", allow());
    rig.world.borrow_mut().foreground = FORM;
    rig.world.borrow_mut().apply = "Send".into();
    rig.person.will(&[Answer::Session]);
    rig.ok("do", json!({"action": "click", "target": "Send"}));
    let asked = rig.person.asked();
    assert!(
        matches!(&asked[..], [Question::Risky { what, .. }] if what == "press \"Send\""),
        "{asked:?}"
    );
    rig.log();
    // By number, by "press", or in a sentence: the same question.
    for call in [
        json!({"action": "click", "target": 2}),
        json!({"action": "press", "target": "Send"}),
        json!({"text": "open send"}),
    ] {
        rig.fails("do", call, "denied: the person said no");
        assert_eq!(rig.person.asked().len(), 1);
    }
    assert!(!rig.log().iter().any(|l| l.starts_with("press")));
}

/// The form with a "Send" button, already read by the agent.
fn sending(name: &str, config: Value) -> Rig {
    let mut rig = Rig::new(name, config);
    rig.world.borrow_mut().foreground = FORM;
    rig.world.borrow_mut().apply = "Send".into();
    rig.read_form();
    rig.log();
    rig
}

fn pressed(rig: &mut Rig) -> bool {
    let log = rig.log();
    log.iter().any(|l| {
        [
            "press", "pixel", "key", "type", "Tap", "invoke", "click", "Drag", "Hold", "Swipe",
            "Draw",
        ]
        .iter()
        .any(|p| l.starts_with(p))
    })
}

#[test]
fn no_way_of_pressing_send_gets_past_the_person() {
    let mut rig = sending("careful", allow());
    rig.ok("look", json!({"w": 1}));
    rig.log();
    // Nobody has agreed to anything: every one of these is refused.
    for step in [
        json!("click 2"),
        json!("click 'Send'"),
        json!("click button:Send"),
        json!(["click", 2]),
        json!("try click 2"),
        json!("tap 2"),
        json!("invoke 2 default"),
        json!("key enter"),
        json!("key Enter"),
        json!("key ctrl+enter"),
        json!(["type", null, "hello\n"]),
        json!(["type", 1, "hello\n"]),
    ] {
        let reply = rig.call("act", json!({"w": 1, "steps": [step]}));
        let text = reply.joined_text();
        assert!(
            text.contains("denied: the person said no"),
            "{step}: {text}"
        );
        assert!(!reply.ok, "{step}: {text}");
        assert_eq!(rig.person.asked().len(), 1, "{step}");
        assert!(!pressed(&mut rig), "{step} was carried out");
    }
}

#[test]
fn a_press_by_pixel_asks_by_what_is_there() {
    let mut rig = sending("careful-pixel", allow());
    rig.ok("look", json!({"w": 1}));
    rig.log();
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["click @120,15"]}),
        "denied: the person said no to press \"Send\"",
    );
    assert!(!pressed(&mut rig));
}

#[test]
fn one_yes_is_for_one_press() {
    let mut rig = sending("careful-once", allow());
    rig.person.will(&[Answer::Session]);
    rig.ok("act", json!({"w": 1, "steps": ["click 2"]}));
    assert_eq!(rig.person.asked().len(), 1);
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "denied:");
    // The plain tool asks once, not again underneath.
    rig.person.asked();
    rig.person.will(&[Answer::Session]);
    rig.ok("do", json!({"action": "click", "target": "Send"}));
    assert_eq!(rig.person.asked().len(), 1);
}

#[test]
fn ordinary_steps_ask_nothing_and_the_person_can_turn_asking_off() {
    let mut rig = Rig::new("careful-not", allow());
    rig.read_form();
    for step in [
        "click 2",
        "key enter",
        "key tab",
        "type 1 'hello'",
        "set 1 'x'",
    ] {
        rig.call("act", json!({"w": 1, "steps": [step]}));
        assert!(rig.person.asked().is_empty(), "{step}");
    }
    let mut open = json!({"approval": "allow", "confirm": "allow"});
    open["shells"] = json!(false);
    let mut rig = sending("careful-off", open);
    rig.ok("act", json!({"w": 1, "steps": ["click 2"]}));
    rig.ok("do", json!({"action": "click", "target": "Send"}));
    assert!(rig.person.asked().is_empty());
}

#[test]
fn the_person_gets_a_receipt_of_what_was_done() {
    let mut rig = Rig::new("receipt", allow());
    rig.read_form();
    let ledger = rig.engine.ledger();
    let receipt = || ledger.lock().unwrap().receipt(Instant::now());
    rig.ok("act", json!({"w": 1, "steps": ["set 1 'Ada'", "click 2"]}));
    let text = receipt();
    for part in [
        "filled in \"Name\"",
        "pressed \"Apply\"",
        "On screen:",
        "empty \"Name\"",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    // Refused is told as not done.
    rig.world.borrow_mut().apply = "Send".into();
    rig.ok("state", json!({"w": 1}));
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "denied:");
    let text = receipt();
    assert!(text.contains("did nothing"), "{text}");
    assert!(text.contains("said no to press 'Send'"), "{text}");
}

#[test]
fn a_person_s_wish_is_theirs_whatever_agents_may_do() {
    for mode in ["takeover", "handsoff", "background", "separate"] {
        let config = json!({"approval": "allow", "mode": mode, "lock_mode": true});
        let mut rig = Rig::new(&format!("wish-{mode}"), config);
        // They are in the window themselves, and have just stopped an agent.
        rig.world.borrow_mut().foreground = FORM;
        rig.call("mode", json!({}));
        let r = rig
            .engine
            .wish(json!({"text": "fill name with Ada then click Apply"}), FORM);
        let text = r.joined_text();
        assert!(r.ok, "{mode}: {text}");
        assert!(text.contains("Clicked \"Apply\"."), "{text}");
        assert!(!text.contains("[1]"), "read out as a list: {text}");
        assert_eq!(
            rig.engine.mode().name(),
            mode,
            "the agents' mode is as before"
        );
    }
}

#[test]
fn a_wish_acts_on_the_window_they_were_in_and_no_other() {
    // Every pretend window holds the same controls, so the rules tell them apart.
    let config = json!({"approval": "allow", "only": ["form.exe"], "mode": "takeover"});
    let mut rig = Rig::new("wish-window", config);
    rig.world.borrow_mut().foreground = FORM;
    let click = json!({"action": "click", "target": "Apply"});
    assert!(rig.engine.wish(click.clone(), FORM).ok);
    rig.log();
    // One that has closed, and one that is off limits: not the window in front
    // instead, nor the last one used.
    for window in [9999, OTHER] {
        let r = rig.engine.wish(click.clone(), window);
        assert!(
            !r.ok && r.joined_text().contains("cannot use that window"),
            "{window}"
        );
    }
    assert!(rig.log().is_empty(), "something was pressed");
}

#[test]
fn stopping_an_agent_does_not_stop_the_person() {
    let mut rig = Rig::new("wish-stopped", allow());
    rig.read_form();
    rig.world.borrow_mut().stop_during_next = true;
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["click 2", "click 2"]}),
        "pressed Esc",
    );
    let click = json!({"action": "click", "target": "Apply"});
    let r = rig.engine.wish(click, FORM);
    assert!(r.ok, "{}", r.joined_text());
    // The agent stays stopped.
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "stopped");
}

#[test]
fn no_client_can_speak_as_the_person() {
    let mut rig = Rig::new("wish-name", allow());
    for method in ["apps", "do", "hello", "status"] {
        let r = rig.call_as("person", method, json!({}));
        assert!(!r.ok && r.joined_text().contains("denied"), "{method}");
    }
    // A wish does not leave the door open.
    rig.engine.wish(json!({"text": "copy"}), FORM);
    assert!(!rig.call_as("person", "apps", json!({})).ok);
}

/// The form in the real-pointer mode, with a "Send" button.
fn reaching(name: &str) -> Rig {
    let mut rig = sending(
        name,
        json!({"approval": "allow", "shells": false, "mode": "takeover"}),
    );
    rig.ok("look", json!({"w": 1}));
    rig.log();
    rig
}

/// The person says no, and nothing may reach the window.
#[track_caller]
fn held_back(rig: &mut Rig, step: Value) {
    rig.person.asked();
    let reply = rig.call("act", json!({"w": 1, "steps": [step]}));
    let text = reply.joined_text();
    assert!(!reply.ok, "{step}: {text}");
    assert!(!pressed(rig), "{step} was carried out: {text}");
}

#[test]
fn a_finger_or_a_pen_on_send_asks_too() {
    let mut rig = reaching("break-gestures");
    for step in [
        json!("draw 2 50,50"),
        json!("draw @120,15"),
        json!("drag @120,15 @121,15"),
        json!("drag @200,200 @120,15"),
        json!("hold 2 0.3"),
        json!("hold @120,15"),
        json!("swipe 2 left 5"),
    ] {
        held_back(&mut rig, step);
    }
}

#[test]
fn other_spellings_of_a_key_ask_too() {
    let mut rig = reaching("break-spelling");
    for step in [
        json!(["key", "enter "]),
        json!(["key", " Return"]),
        json!(["key", "alt + s"]),
        json!(["key", "control+return"]),
        json!(["key", "shift+enter"]),
        json!(["key", "ctrl+shift+enter"]),
        json!(["type", null, "hello\r"]),
    ] {
        held_back(&mut rig, step);
    }
    rig.world.borrow_mut().field = Some(Role::Item);
    rig.ok("state", json!({"w": 1}));
    held_back(&mut rig, json!(["key", "ctrl+delete"]));
}

#[test]
fn a_send_button_that_wakes_up_as_the_text_lands_is_asked_about() {
    let mut rig = sending("break-asleep", allow());
    rig.world.borrow_mut().apply_flags = Flags::DISABLED;
    rig.ok("state", json!({"w": 1}));
    held_back(&mut rig, json!(["type", 1, "hello\n"]));
}

#[test]
fn typing_at_a_send_link_is_a_press() {
    let mut rig = sending("break-type-at", allow());
    held_back(&mut rig, json!(["type", 2, " "]));
}

#[test]
fn a_button_named_only_by_its_text_or_at_length_is_asked_about() {
    let mut rig = Rig::new("break-nameless", allow());
    rig.world.borrow_mut().apply = String::new();
    rig.world.borrow_mut().apply_child = Some("Send".into());
    rig.read_form();
    rig.ok("look", json!({"w": 1}));
    rig.log();
    held_back(&mut rig, json!("click @120,15"));
    held_back(&mut rig, json!("click 2"));
    rig.world.borrow_mut().apply_child = None;
    rig.world.borrow_mut().apply = "Pay 40.00 pounds to John Smith account ending 1234".into();
    rig.ok("state", json!({"w": 1}));
    held_back(&mut rig, json!("click 2"));
}

#[test]
fn a_window_that_cannot_be_read_is_not_pressed_blind() {
    let mut rig = sending("break-unread", allow());
    rig.world.borrow_mut().unreadable = true;
    held_back(&mut rig, json!("key enter"));
}

#[test]
fn a_name_that_changes_while_asking_is_not_pressed() {
    for plain in [false, true] {
        let mut rig = sending(&format!("break-rename-{plain}"), allow());
        let person = rig.person.clone();
        rig.world.borrow_mut().renamed = Some((person, "Delete everything".into()));
        rig.person.will(&[Answer::Session]);
        let reply = if plain {
            rig.call("do", json!({"action": "click", "target": "Send"}))
        } else {
            rig.call("act", json!({"w": 1, "steps": ["click 2"]}))
        };
        assert!(!reply.ok, "{}", reply.joined_text());
        assert!(!pressed(&mut rig), "plain={plain}");
    }
}

#[test]
fn a_yes_nobody_collected_does_not_last() {
    let mut rig = Rig::new("break-stale", allow());
    rig.world.borrow_mut().quick = true;
    let (home, world) = (rig.home.clone(), rig.world.clone());
    rig.engine = build(&home, &world, &rig.person, None);
    rig.world.borrow_mut().apply = "Send".into();
    rig.read_form();
    rig.log();
    *rig.person.delay.lock().unwrap() = Duration::from_millis(150);
    rig.person.will(&[Answer::Session]);
    let click = json!({"w": 1, "steps": ["click 2"]});
    rig.fails("act", click.clone(), "waiting");
    std::thread::sleep(Duration::from_millis(600));
    rig.fails("act", click, "waiting");
    assert!(!pressed(&mut rig));
}

#[test]
fn a_yes_is_for_the_step_and_the_page_it_was_asked_about() {
    let mut rig = Rig::new("break-carry", allow());
    rig.world.borrow_mut().quick = true;
    let (home, world) = (rig.home.clone(), rig.world.clone());
    rig.engine = build(&home, &world, &rig.person, None);
    rig.world.borrow_mut().apply = "Send".into();
    rig.read_form();
    rig.log();
    *rig.person.delay.lock().unwrap() = Duration::from_millis(80);
    rig.person.will(&[Answer::Session]);
    rig.fails("act", json!({"w": 1, "steps": ["click 2"]}), "waiting");
    std::thread::sleep(Duration::from_millis(60));
    // Another way of pressing it is another question.
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["invoke 2 invoke"]}),
        "waiting",
    );
    assert!(!pressed(&mut rig));
}

#[test]
fn one_yes_is_not_for_a_key_pressed_over_and_over() {
    let mut rig = reaching("break-repeat");
    rig.person.will(&[Answer::Session]);
    held_back(&mut rig, json!("key enter*5"));
    rig.person.will(&[Answer::Session]);
    rig.ok("act", json!({"w": 1, "steps": ["click 2 3"]}));
    let asked = rig.person.asked();
    assert!(
        matches!(&asked[..], [Question::Risky { what, .. }] if what == "press \"Send\" 3 times"),
        "{asked:?}"
    );
    // A double click asked for in plain words is asked about once.
    rig.person.will(&[Answer::Session]);
    rig.ok("do", json!({"text": "double click send"}));
    assert_eq!(rig.person.asked().len(), 1);
}

#[test]
fn asking_turned_on_during_a_batch_counts_at_once() {
    let mut open = allow();
    open["confirm"] = json!("allow");
    let mut rig = sending("break-config", open);
    let file = rig.home.join("config.json");
    let on = Config::change(&file, "confirm", json!("ask"));
    on.unwrap();
    held_back(&mut rig, json!("click 2"));
}

#[test]
fn ordinary_work_is_not_asked_about() {
    let mut rig = sending("break-needless", allow());
    for name in ["Order history", "Sort order", "View order status"] {
        rig.world.borrow_mut().apply = name.into();
        rig.ok("state", json!({"w": 1}));
        rig.ok("act", json!({"w": 1, "steps": ["click 2"]}));
        assert!(rig.person.asked().is_empty(), "{name}");
    }
    rig.world.borrow_mut().apply = "Send".into();
    rig.world.borrow_mut().field = Some(Role::Document);
    rig.ok("state", json!({"w": 1}));
    for step in ["key enter", "key shift+enter", "invoke 2 focus"] {
        rig.call("act", json!({"w": 1, "steps": [step]}));
        assert!(rig.person.asked().is_empty(), "{step}");
    }
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["key ctrl+enter"]}),
        "denied",
    );
}

#[test]
fn a_receipt_keeps_secrets_and_the_agent_s_words_out() {
    let mut rig = Rig::new("break-receipt", allow());
    rig.world.borrow_mut().field_flags = Flags::PASSWORD;
    rig.world.borrow_mut().value = "hunter2".into();
    rig.read_form();
    let ledger = rig.engine.ledger();
    let receipt = || ledger.lock().unwrap().receipt(Instant::now());
    // "Show password": the field stops saying it is secret.
    rig.world.borrow_mut().field_flags = Flags::default();
    rig.ok("act", json!({"w": 1, "steps": ["key tab"]}));
    let text = receipt();
    assert!(!text.contains("hunter2"), "{text}");
    rig.call(
        "act",
        json!({"w": 1, "steps": ["click 'Your bank says ring 0800'"]}),
    );
    let text = receipt();
    assert!(!text.contains("0800"), "{text}");
}

#[test]
fn a_receipt_names_what_a_pixel_or_a_repeated_key_did() {
    let mut rig = Rig::new("break-receipt-pixel", allow());
    rig.read_form();
    rig.ok("look", json!({"w": 1}));
    let ledger = rig.engine.ledger();
    let receipt = || ledger.lock().unwrap().receipt(Instant::now());
    rig.ok(
        "act",
        json!({"w": 1, "steps": ["click @120,15", "key tab*3"]}),
    );
    let text = receipt();
    assert!(text.contains("pressed \"Apply\""), "{text}");
    assert!(text.contains("pressed tab 3 times"), "{text}");
}

#[test]
fn a_repeated_key_stops_when_the_next_press_would_send() {
    let mut rig = Rig::new("break-repeat-after", allow());
    rig.read_form();
    rig.log();
    // The first Enter brings up "Send", which the second would press.
    rig.world.borrow_mut().after_key = Some("Send".into());
    rig.fails(
        "act",
        json!({"w": 1, "steps": ["key enter*3"]}),
        "one_press",
    );
    let presses = rig.log().iter().filter(|l| l.starts_with("key")).count();
    assert_eq!(presses, 1);
}
