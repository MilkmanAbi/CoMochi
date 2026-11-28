//! `assist`: show and tell the person things, and guide them, without touching
//! any app.

use super::{Call, Engine, Reply};
use crate::assist::{Help, Spot};
use crate::model::{Flags, Rect};
use crate::picture::Picture;
use crate::platform::{Gesture, InputRules, WindowInfo};
use crate::policy::Tier;
use crate::present::{Lens, Overlay, Shape};
use crate::render::clean;
use crate::steps::At;
use serde_json::Value;
use std::time::{Duration, Instant};

const MAX_STEPS: usize = 20;
/// Most shapes on screen at once, across sessions.
const MAX_OVERLAYS: usize = 24;
/// Half the size of the box drawn around a pixel target.
const AROUND_PIXEL: i32 = 18;

impl Engine {
    /// Where a step is, on screen.
    fn spot_rect(
        &mut self,
        call: &Call,
        window: Option<&(u64, WindowInfo)>,
        spot: Spot,
    ) -> Result<Rect, String> {
        let (number, info) = window.ok_or("give w, the window this is about")?;
        match spot {
            Spot::Window => Ok(info.rect),
            Spot::At(At::Pixel(x, y)) => {
                let (origin, scale) = self
                    .session(&call.session)
                    .views
                    .get(number)
                    .and_then(|v| v.picture)
                    .ok_or("call look before pixel targets")?;
                let (sx, sy) = Picture::to_screen(origin, scale, x, y);
                Ok(Rect {
                    x: sx - AROUND_PIXEL,
                    y: sy - AROUND_PIXEL,
                    w: AROUND_PIXEL * 2,
                    h: AROUND_PIXEL * 2,
                })
            }
            Spot::At(At::Ref(r)) => {
                let session = self.session(&call.session);
                let line = session
                    .memory
                    .line(*number, r)
                    .ok_or_else(|| format!("stale: ref {r} is not there; call state"))?;
                let handle = line.node.handle.ok_or("that element has no live handle")?;
                let fallback = line.node.rect;
                let live = session
                    .views
                    .get(number)
                    .and_then(|v| v.elements.as_deref())
                    .and_then(|e| e.reveal(handle));
                live.or(Some(fallback))
                    .filter(|r| !r.is_empty())
                    .ok_or_else(|| format!("ref {r} has no area on screen"))
            }
        }
    }

    /// Draws every session's overlays.
    pub(super) fn redraw(&mut self) -> Result<(), String> {
        let all: Vec<Overlay> = self.overlays.values().flatten().cloned().collect();
        self.presenter.draw(&all)
    }

    pub(super) fn clear_overlays_of(&mut self, session: &str) {
        if self.overlays.remove(session).is_some() {
            if let Err(e) = self.redraw() {
                eprintln!("comochi: could not clear overlays: {e}");
            }
        }
    }

    pub(super) fn assist(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let steps = params["steps"]
            .as_array()
            .filter(|s| !s.is_empty())
            .ok_or("steps must be a non-empty array like [\"arrow 5 'Click here'\"]")?;
        if steps.len() > MAX_STEPS {
            return Err(format!("at most {MAX_STEPS} steps"));
        }
        let window = if params["w"].is_null() {
            None
        } else {
            Some(self.window(call, params, Tier::View)?)
        };
        // Descriptors are looked up in the window as it is now: showing and
        // telling changes nothing in it.
        let mut named = false;
        for s in steps {
            let _ = Help::parse_with(s, &mut |_: &crate::find::Find| {
                named = true;
                Ok(0)
            });
        }
        let lines = match (&window, named) {
            (Some((number, info)), true) => {
                self.refresh(&call.session, *number, info.id)?;
                self.session(&call.session).memory.lines(*number).to_vec()
            }
            _ => Vec::new(),
        };
        let parsed = steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                Help::parse_with(s, &mut |f: &crate::find::Find| {
                    crate::find::resolve(&lines, f, crate::find::Match::Part)
                })
                .map_err(|e| format!("step {}: {e}", i + 1))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if window.is_none() && parsed.iter().any(|h| h.spot().is_some()) {
            return Err("give w, the window these steps are about".into());
        }
        if let Some((number, _)) = &window {
            let needs_refs = parsed
                .iter()
                .any(|h| h.spot().and_then(Spot::reference).is_some());
            if needs_refs && !named && self.session(&call.session).memory.latest(*number).is_none()
            {
                return Err("call state first so refs exist".into());
            }
        }

        let total = parsed.len();
        let mut done = Vec::new();
        let mut failure = None;
        let mut drawn = false;
        for (i, help) in parsed.iter().enumerate() {
            match self.help(call, window.as_ref(), help, &mut drawn) {
                Ok(word) => done.push(word),
                Err(why) => {
                    failure = Some((i, help.name(), why));
                    break;
                }
            }
        }
        if drawn {
            if let Err(e) = self.redraw() {
                failure.get_or_insert((total, "draw", format!("could not draw: {e}")));
            }
        }
        let text = match failure {
            None => format!("ok {total}/{total} {}", done.join(",")),
            Some((i, what, why)) => format!("fail {}/{total} {what}: {why}", i + 1),
        };
        let ok = text.starts_with("ok");
        Ok(Reply {
            ok,
            content: vec![comochi_proto::Content::text(text)],
        })
    }

    fn add_overlay(&mut self, call: &Call, window: Option<&(u64, WindowInfo)>, shape: Shape) {
        let (window, frame) = window.map_or((None, Rect::default()), |(_, i)| (Some(i.id), i.rect));
        let total: usize = self.overlays.values().map(Vec::len).sum();
        let mine = self.overlays.entry(call.session.clone()).or_default();
        // The oldest goes first when there are too many.
        if total >= MAX_OVERLAYS && !mine.is_empty() {
            mine.remove(0);
        }
        mine.push(Overlay {
            shape,
            window,
            frame,
        });
    }

    fn help(
        &mut self,
        call: &Call,
        window: Option<&(u64, WindowInfo)>,
        help: &Help,
        drawn: &mut bool,
    ) -> Result<&'static str, String> {
        let shaped = |shape: fn(Rect) -> Shape, spot: Spot, caption: &Option<String>| {
            (shape, spot, caption.clone())
        };
        let marking = match help {
            Help::Highlight { spot, caption } => {
                Some(shaped(|rect| Shape::Outline { rect }, *spot, caption))
            }
            Help::Arrow { spot, caption } => {
                Some(shaped(|target| Shape::Arrow { target }, *spot, caption))
            }
            Help::Spotlight { spot, caption } => {
                Some(shaped(|rect| Shape::Spotlight { rect }, *spot, caption))
            }
            _ => None,
        };
        if let Some((shape, spot, caption)) = marking {
            let rect = self.spot_rect(call, window, spot)?;
            self.add_overlay(call, window, shape(rect));
            if let Some(text) = caption {
                self.add_overlay(call, window, Shape::Caption { near: rect, text });
            }
            *drawn = true;
            return Ok(help.name());
        }
        match help {
            Help::Label { spot, text } => {
                let near = self.spot_rect(call, window, *spot)?;
                self.add_overlay(
                    call,
                    window,
                    Shape::Caption {
                        near,
                        text: text.clone(),
                    },
                );
                *drawn = true;
            }
            Help::Clear => {
                self.overlays.remove(&call.session);
                *drawn = true;
                if self.lens.as_deref() == Some(call.session.as_str()) {
                    self.presenter.lens(None)?;
                    self.lens = None;
                }
            }
            Help::Explain { spot, text } => {
                // Never over a password box: it must stay plainly visible.
                if let (Spot::At(At::Ref(r)), Some((number, _))) = (spot, window) {
                    let password = self
                        .session(&call.session)
                        .memory
                        .line(*number, *r)
                        .is_some_and(|l| l.node.flags.has(Flags::PASSWORD));
                    if password {
                        return Err("explain never covers a password field".into());
                    }
                }
                let over = self.spot_rect(call, window, *spot)?;
                self.add_overlay(
                    call,
                    window,
                    Shape::Explain {
                        over,
                        text: clean(text, 300),
                    },
                );
                *drawn = true;
            }
            Help::Focus(spots) => {
                let rects = spots
                    .iter()
                    .map(|s| self.spot_rect(call, window, *s))
                    .collect::<Result<Vec<_>, _>>()?;
                self.add_overlay(call, window, Shape::Focus { rects });
                *drawn = true;
            }
            Help::Enlarge { spot, factor } => {
                if *factor <= 1.0 {
                    self.presenter.lens(None)?;
                    self.lens = None;
                } else {
                    let source = match spot {
                        Some(s) => Some(self.spot_rect(call, window, *s)?),
                        None => None,
                    };
                    let (owner, frame) =
                        window.map_or((None, Rect::default()), |(_, i)| (Some(i.id), i.rect));
                    self.presenter.lens(Some(&Lens {
                        source,
                        window: owner,
                        frame,
                        factor: *factor,
                    }))?;
                    self.lens = Some(call.session.clone());
                }
            }
            Help::Zoom { level, spot } => {
                let centre = match spot {
                    Some(spot) => Some(self.spot_rect(call, window, *spot)?.center()),
                    None => None,
                };
                self.presenter.zoom(*level, centre)?;
                self.zoom = (*level, centre);
            }
            Help::Colours(colours) => self.presenter.colours(*colours)?,
            Help::Speak(text) => self.presenter.speak(text)?,
            Help::Read(r) => {
                let (number, _) = window.ok_or("give w")?;
                let line = self
                    .session(&call.session)
                    .memory
                    .line(*number, *r)
                    .ok_or_else(|| format!("stale: ref {r} is not there; call state"))?;
                if line.node.flags.has(Flags::PASSWORD) {
                    return Err("password fields are never read aloud".into());
                }
                let mut text = line.node.name.clone();
                if let Some(value) = line
                    .node
                    .value
                    .as_deref()
                    .filter(|v| *v != text && !v.trim().is_empty())
                {
                    if !text.is_empty() {
                        text.push_str(": ");
                    }
                    text.push_str(value);
                }
                if text.trim().is_empty() {
                    return Err(format!("ref {r} has no text to read"));
                }
                self.presenter.speak(&text)?;
            }
            Help::Beep(chime) => self.presenter.chime(*chime),
            Help::Point(spot) => {
                let rules = crate::behaviour::of(self.mode()).input;
                if !rules.real_input {
                    return Err(
                        "needs_foreground: pointing moves the pointer, which background mode does not"
                            .into(),
                    );
                }
                let at = self.spot_rect(call, window, *spot)?.center();
                let (_, info) = window.ok_or("give w")?;
                let gesture = Gesture::Hover { at, millis: 300 };
                self.platform
                    .gesture(info.id, &gesture, InputRules { ..rules })
                    .map_err(|r| format!("{}: {}", r.code, r.detail))?;
            }
            Help::WaitClick { spot, seconds } => {
                let rect = self.spot_rect(call, window, *spot)?;
                let since = Instant::now();
                let limit = Duration::from_secs(*seconds);
                while !self.presenter.clicked_inside(rect, since) {
                    self.collect_replies();
                    self.drive_guide();
                    if self.stopped {
                        return Err(super::control::STOPPED.into());
                    }
                    if since.elapsed() >= limit {
                        return Err(format!(
                            "waiting: no click there after {seconds} s; send the same step again \
                             to keep waiting, or offer more help"
                        ));
                    }
                    self.platform.sleep(Duration::from_millis(100));
                }
                return Ok("clicked");
            }
            _ => unreachable!("handled above"),
        }
        Ok(help.name())
    }
}
