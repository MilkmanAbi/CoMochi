//! `state` and `look`, and the reads that actions need.

use super::apps::short_app;
use super::{Call, Engine, Reply, Signature};
use crate::memory::{Query, DEFAULT_BUDGET};
use crate::model::{Actions, Flags, Rect};
use crate::picture::{self, Picture};
use crate::platform::{Reading, WindowId, WindowInfo};
use crate::policy::Tier;
use crate::render::{clean, Line};
use crate::steps::whole;
use base64::Engine as _;
use comochi_proto::Content;
use serde_json::Value;

fn header(number: u64, info: &WindowInfo) -> String {
    let minimized = if info.minimized { " min" } else { "" };
    format!(
        "w{number} {} \"{}\"{minimized}",
        short_app(&info.app),
        clean(&info.title, 60)
    )
}

impl Engine {
    /// Changes when a dialog or menu opens or closes. Cheap to ask.
    pub(super) fn signature(&mut self, window: WindowId) -> Signature {
        let enabled = self.platform.window(window).is_some_and(|i| i.enabled);
        (enabled, self.platform.popups(window))
    }

    fn read(&mut self, window: WindowId) -> Result<(Signature, Reading), String> {
        // Taken before the read: a change during it is noticed afterwards.
        let signature = self.signature(window);
        let reading = self
            .platform
            .read(window)
            .map_err(|e| format!("cannot read the window: {e}"))?;
        Ok((signature, reading))
    }

    /// Reads the window again; refs follow the UI, the caller's baseline stays.
    pub(super) fn refresh(
        &mut self,
        session: &str,
        number: u64,
        window: WindowId,
    ) -> Result<(), String> {
        let (signature, reading) = self.read(window)?;
        let session = self.session(session);
        session.memory.refresh(number, &reading.root);
        let view = session.views.entry(number).or_default();
        view.elements = Some(reading.elements);
        view.signature = signature;
        Ok(())
    }

    /// Reads the window and describes it as the query asks.
    pub(super) fn observe(
        &mut self,
        session: &str,
        number: u64,
        info: &WindowInfo,
        query: &Query,
    ) -> Result<String, String> {
        let (signature, reading) = self.read(info.id)?;
        let mut header = header(number, info);
        if reading.truncated {
            header.push_str(" (tree truncated)");
        }
        let session = self.session(session);
        let observation = session
            .memory
            .observe(number, &header, &reading.root, query);
        let view = session.views.entry(number).or_default();
        view.elements = Some(reading.elements);
        view.signature = signature;
        Ok(observation.text)
    }

    pub(super) fn stale(&mut self, session: &str, number: u64, r: u32) -> String {
        match self.session(session).memory.suggest(number, r) {
            Some(other) => format!("stale: ref {r} is gone; {other} looks like it"),
            None => format!("stale: ref {r} is not there; call state"),
        }
    }

    pub(super) fn state(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let (number, info) = self.window(call, params, Tier::View)?;
        let query = Query {
            since: params["since"].as_str().map(str::to_string),
            q: params["q"]
                .as_str()
                .filter(|q| !q.is_empty())
                .map(str::to_string),
            at: whole(&params["at"]).map(|r| r as u32),
            budget: whole(&params["budget"])
                .map_or(DEFAULT_BUDGET, |b| b.clamp(100, 8000) as usize),
            tabs: super::flag(&params["tabs"]).unwrap_or(false),
        };
        Ok(Reply::text(self.observe(
            &call.session,
            number,
            &info,
            &query,
        )?))
    }

    pub(super) fn look(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let (number, info) = self.window(call, params, Tier::View)?;
        let long_edge = match params["size"].as_str() {
            None | Some("s") => 768,
            Some("m") => 1280,
            Some("l") => 1568,
            Some(other) => return Err(format!("size is s, m or l, not {other}")),
        };
        let at = whole(&params["at"]).map(|r| r as u32);
        let marks = super::flag(&params["marks"]).unwrap_or(false);
        if at.is_some() || marks {
            if self.session(&call.session).memory.latest(number).is_none() {
                return Err("call state first so refs exist".into());
            }
            self.refresh(&call.session, number, info.id)?;
        }
        let crop = match at {
            Some(r) => match self.session(&call.session).memory.line(number, r) {
                Some(line) => Some(line.node.rect),
                None => return Err(self.stale(&call.session, number, r)),
            },
            None => None,
        };
        let marked: Vec<(u32, Rect)> = if marks {
            // Only refs the caller has actually been shown mean anything.
            let memory = &self.session(&call.session).memory;
            memory
                .known_visible(number)
                .keys()
                .filter_map(|&r| memory.line(number, r))
                .filter(|l| Actions(l.node.actions.0 & !Actions::SCROLL.0).any())
                .filter(|l| !l.node.rect.is_empty() && !l.node.flags.has(Flags::DISABLED))
                .map(|l: &Line| (l.r, l.node.rect))
                .collect()
        } else {
            Vec::new()
        };
        let shot = self.platform.capture(info.id)?;
        let picture = picture::render(shot, crop, long_edge, &marked)?;
        let Picture {
            origin,
            scale,
            width,
            height,
            ref jpeg,
        } = picture;
        self.session(&call.session)
            .views
            .entry(number)
            .or_default()
            .picture = Some((origin, scale));
        Ok(Reply {
            ok: true,
            content: vec![
                Content::text(format!("w{number} {width}x{height}")),
                Content::Image {
                    data: base64::engine::general_purpose::STANDARD.encode(jpeg),
                    mime_type: "image/jpeg".into(),
                },
            ],
        })
    }
}
