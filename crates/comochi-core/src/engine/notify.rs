//! `notify`: messages to the person, and their answers. CoMochi uses the same
//! cards for what only the person can do, such as a Windows permission prompt.

use super::{Call, Engine, Reply};
use crate::notify::{Board, Kind, Notice, Reply as Answer, MAX_OPTIONS, MAX_TEXT};
use crate::render::clean;
use crate::steps::whole;
use serde_json::Value;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

const MAX_OPTION: usize = 40;
pub(super) const UAC: &str = "uac: Windows is asking the user for permission (User Account \
Control). That is normal when the task needs it, and CoMochi has told them. Wait for their answer \
(wait idle, or check again shortly), then carry on";
const UAC_NOTICE: &str = "Windows is asking for permission (User Account Control). Only you \
can answer it. If it is for something you asked your assistant to do, choose Yes; if you are \
not sure why it appeared, choose No.";
const ASK_NOWHERE: &str = "question: the user pressed \"what's this?\" but not over a window";
const ASK_OFF_LIMITS: &str =
    "question: the user pressed \"what's this?\" over a window you may not \
read; tell them you cannot see that one";
const UAC_ELSEWHERE: &str = "Windows is asking for permission on your assistant's own desktop. \
Open the CoMochi viewer from the tray to answer it.";
/// How long an agent's note about a coming permission prompt counts.
const REASON_FOR: Duration = Duration::from_secs(180);

fn describe(answer: &Option<Answer>) -> String {
    match answer {
        None => "no answer yet".into(),
        Some(Answer::Chose(option)) => format!("answer: {option}"),
        Some(Answer::Stop) => "the user pressed Stop".into(),
        Some(Answer::Dismissed) => "closed by the user".into(),
    }
}

impl Engine {
    /// Takes in what the person did with cards. Stop works like Esc.
    pub(super) fn collect_replies(&mut self) {
        for (id, reply) in self.presenter.replies() {
            if reply == Answer::Stop {
                self.stopped = true;
                // Stop also dismisses what a departed agent left on screen.
                self.clear_departed(|_| true);
            }
            self.notices.answer(id, reply);
        }
    }

    fn show(
        &mut self,
        session: &str,
        notice: Notice,
        replacing: Option<u64>,
    ) -> Result<u64, String> {
        let notice = self.notices.add(session, notice, replacing);
        self.presenter.notify(&notice)?;
        Ok(notice.id)
    }

    /// Takes down a departed session's cards that would otherwise wait for
    /// ever: nobody is left to act on Stop or an answer.
    pub(super) fn drop_cards_of(&mut self, session: &str) {
        let open: Vec<u64> = self
            .notices
            .entries
            .iter()
            .filter(|e| e.session == session && e.reply.is_none() && e.notice.kind.stays())
            .map(|e| e.notice.id)
            .collect();
        for id in open {
            self.presenter.dismiss(id);
            self.notices.answer(id, Answer::Dismissed);
        }
    }

    /// A "what's this?" from the person, for an agent's reply: the control
    /// under the pointer when they pressed the key.
    pub(super) fn question_for(&mut self, call: &Call, method: &str) -> Option<String> {
        let session = call.session.as_str();
        let now = Instant::now();
        self.asked
            .extend(self.presenter.questions().into_iter().map(|p| (p, now)));
        self.asked
            .retain(|(_, when)| when.elapsed() < Duration::from_secs(600));
        if self.asked.is_empty()
            || session.is_empty()
            || session == "comochi"
            || !comochi_proto::method::AGENT.contains(&method)
        {
            return None;
        }
        let (at, _) = self.asked.remove(0);
        let Some(window) = self.platform.window_at(at) else {
            return Some(ASK_NOWHERE.into());
        };
        // Only what this agent may read: nothing of an off-limits window, not
        // even its number.
        let info = self.platform.window(window)?;
        if self
            .allow(call, &info.app, info.pid, crate::policy::Tier::View)
            .is_err()
        {
            return Some(ASK_OFF_LIMITS.into());
        }
        let number = self.windows.number(window);
        let title = self
            .platform
            .window(window)
            .map(|w| clean(&w.title, 60))
            .unwrap_or_default();
        let control = match self.refresh(session, number, window) {
            Ok(()) => {
                let memory = &self.session(session).memory;
                let (x, y) = at;
                memory
                    .lines(number)
                    .iter()
                    .filter(|l| !l.hidden && !l.node.rect.is_empty())
                    .filter(|l| {
                        let r = l.node.rect;
                        x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
                    })
                    .min_by_key(|l| i64::from(l.node.rect.w) * i64::from(l.node.rect.h))
                    .map(|l| format!("{} {}", l.r, clean(&l.body, 80)))
            }
            Err(_) => None,
        };
        Some(match control {
            Some(c) => format!(
                "question: the user pressed \"what's this?\" on w{number} \"{title}\": {c}. \
                 Explain it in plain words (assist explain or speak)"
            ),
            None => format!(
                "question: the user pressed \"what's this?\" on w{number} \"{title}\". \
                 Explain it in plain words (assist explain or speak)"
            ),
        })
    }

    /// Follows Windows permission prompts. Call every few seconds.
    pub(super) fn watch_prompts(&mut self) {
        if self.worker {
            return;
        }
        let open = self.platform.secure_prompt();
        match (open, self.uac_notice) {
            (true, None) => {
                // The agent may have said what the prompt is for.
                let reason = self
                    .notices
                    .entries
                    .iter()
                    .rev()
                    .find(|e| {
                        e.session != "comochi"
                            && e.notice.kind == Kind::Attention
                            && e.at.elapsed() < REASON_FOR
                    })
                    .map(|e| e.notice.text.clone());
                let text = match reason {
                    Some(reason) => format!("{UAC_NOTICE} Your assistant said: {reason}"),
                    None => UAC_NOTICE.into(),
                };
                let notice = Notice {
                    id: 0,
                    kind: Kind::Attention,
                    text: clean(&text, MAX_TEXT),
                    percent: None,
                    options: Vec::new(),
                    sound: true,
                    speak: false,
                };
                match self.show("comochi", notice, None) {
                    Ok(id) => self.uac_notice = Some(id),
                    Err(e) => eprintln!("comochi: could not show a notice: {e}"),
                }
            }
            (false, Some(id)) => {
                self.presenter.dismiss(id);
                self.uac_notice = None;
            }
            _ => {}
        }
    }

    /// A permission prompt on the separate desktop, which the person answers
    /// through the viewer: tell them, once while it lasts.
    pub(super) fn prompt_elsewhere(&mut self, response: &comochi_proto::Response) {
        let asking = response.content.iter().any(|c| match c {
            comochi_proto::Content::Text { text } => text.contains("uac:"),
            _ => false,
        });
        let recent = self.notices.entries.iter().any(|e| {
            e.session == "comochi" && e.notice.text == UAC_ELSEWHERE && e.at.elapsed() < REASON_FOR
        });
        if !asking || recent {
            return;
        }
        let notice = Notice {
            id: 0,
            kind: Kind::Attention,
            text: UAC_ELSEWHERE.into(),
            percent: None,
            options: Vec::new(),
            sound: true,
            speak: false,
        };
        if let Err(e) = self.show("comochi", notice, None) {
            eprintln!("comochi: could not show a notice: {e}");
        }
    }

    pub(super) fn notify(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        self.collect_replies();
        if let Some(id) = whole(&params["id"]) {
            let entry = self
                .notices
                .get(id)
                .ok_or_else(|| format!("no notice n{id}"))?;
            if entry.reply.is_none() && entry.notice.kind == Kind::Ask {
                return Err(format!("waiting: n{id} has no answer yet; ask again later"));
            }
            return Ok(Reply::text(format!("n{id} {}", describe(&entry.reply))));
        }
        let Some(text) = params["text"]
            .as_str()
            .map(|t| clean(t, MAX_TEXT))
            .filter(|t| !t.is_empty())
        else {
            return Ok(Reply::text(recent(&self.notices, &call.session)));
        };
        let options: Vec<String> = match &params["options"] {
            Value::Null => Vec::new(),
            Value::Array(list) => list
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(|o| clean(o, MAX_OPTION))
                        .filter(|o| !o.is_empty())
                })
                .collect::<Option<Vec<_>>>()
                .ok_or("options is a list of short texts")?,
            _ => return Err("options is a list of short texts".into()),
        };
        let kind = match params["kind"].as_str() {
            Some(k) => {
                Kind::parse(k).ok_or("kind is info, progress, done, stuck, attention or ask")?
            }
            None if !options.is_empty() => Kind::Ask,
            None => Kind::Info,
        };
        if kind == Kind::Ask && !(1..=MAX_OPTIONS).contains(&options.len()) {
            return Err(format!("ask needs 1 to {MAX_OPTIONS} options"));
        }
        if kind != Kind::Ask && !options.is_empty() {
            return Err("options are for kind ask".into());
        }
        let settings = call.config.notify;
        let notice = Notice {
            id: 0,
            kind,
            text,
            percent: whole(&params["percent"]).map(|p| p.min(100) as u8),
            options,
            sound: settings.sound,
            speak: settings.speak,
        };
        let progress = self.notices.open_progress(&call.session);
        let replacing = if kind == Kind::Progress {
            progress
        } else {
            None
        };
        let id = self.show(&call.session, notice, replacing)?;
        if kind == Kind::Done {
            if let Some(progress) = progress {
                self.presenter.dismiss(progress);
                self.notices.answer(progress, Answer::Dismissed);
            }
        }
        let quiet = self.presenter.quiet().map(|why| {
            format!(" quietly: {why}, so it went to the notification centre without popping up")
        });
        if kind != Kind::Ask {
            return Ok(Reply::text(format!(
                "n{id} shown{}",
                quiet.unwrap_or_default()
            )));
        }
        if let Some(quiet) = quiet {
            return Err(format!(
                "waiting: n{id} was shown{quiet}; the user may not see it soon. Call notify \
                 with id {id} later"
            ));
        }
        // A question waits a while for the person, then asks to be retried.
        let start = Instant::now();
        loop {
            self.collect_replies();
            self.drive_guide();
            if let Some(reply) = self.notices.get(id).and_then(|e| e.reply.clone()) {
                return Ok(Reply::text(format!("n{id} {}", describe(&Some(reply)))));
            }
            if start.elapsed() >= self.answer_wait {
                return Err(format!(
                    "waiting: n{id} has no answer yet; call notify with id {id} later"
                ));
            }
            self.platform.sleep(Duration::from_millis(100));
        }
    }
}

fn recent(board: &Board, session: &str) -> String {
    let mut text = String::new();
    for entry in board
        .entries
        .iter()
        .filter(|e| e.session == session || e.session == "comochi")
    {
        let _ = writeln!(
            text,
            "n{} {} \"{}\" - {}",
            entry.notice.id,
            entry.notice.kind.name(),
            clean(&entry.notice.text, 60),
            describe(&entry.reply)
        );
    }
    if text.is_empty() {
        "no notices".into()
    } else {
        text.trim_end().to_string()
    }
}
