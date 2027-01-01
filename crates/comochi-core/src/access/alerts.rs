//! Programs asking for attention by flashing on the taskbar, for someone who
//! cannot hear them ring: which cards to show, and when to bring them up again.
//! Only the program's name and its window's title are kept, in memory.

use std::time::{Duration, Instant};

/// The most cards shown at once.
pub const MOST_CARDS: usize = 3;
/// Flashes closer together than this are one and the same asking.
pub const ONE_ASKING: Duration = Duration::from_secs(5);
/// The longest title shown, in characters.
const MOST_TITLE: usize = 80;

/// The reminder time the person chose, kept sensible.
pub fn every(seconds: u32) -> Duration {
    Duration::from_secs(u64::from(seconds.clamp(15, 600)))
}

/// A program's name as a person says it, from its file name.
pub fn program_name(app: &str) -> String {
    let lower = app.to_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    let known = match stem {
        "ms-teams" | "teams" | "msteams" => "Teams",
        "outlook" | "olk" => "Outlook",
        "whatsapp" | "whatsapp.root" => "WhatsApp",
        "msedge" => "Edge",
        "winword" => "Word",
        "powerpnt" => "PowerPoint",
        "" | "unknown" => "A program",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let mut letters = stem.replace(['_', '-'], " ").chars().collect::<Vec<_>>();
    if let Some(first) = letters.first_mut() {
        *first = first.to_uppercase().next().unwrap_or(*first);
    }
    letters.into_iter().collect()
}

/// One card, as it is to be shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// Which program, to dismiss it by.
    pub app: String,
    pub heading: String,
    pub title: String,
    /// How often and how long it has been asking; may be empty.
    pub note: String,
}

struct Alert {
    app: String,
    window: isize,
    title: String,
    times: u32,
    since: Instant,
    flashed: Instant,
    shown: Instant,
    /// Kept while it goes on flashing, so that dismissing is not undone at once.
    dismissed: bool,
}

impl Alert {
    fn heading(&self) -> String {
        format!("{} wants your attention", program_name(&self.app))
    }
}

pub struct Alerts {
    every: Duration,
    /// One for each program, in the order they first asked.
    waiting: Vec<Alert>,
}

impl Alerts {
    pub fn new(every: Duration) -> Alerts {
        Alerts {
            every,
            waiting: Vec::new(),
        }
    }

    pub fn set_every(&mut self, every: Duration) {
        self.every = every;
    }

    /// A window flashed. `front` is whether the person is already in it. Returns
    /// what to tell a screen reader when this is a new asking.
    pub fn flash(
        &mut self,
        app: &str,
        window: isize,
        title: &str,
        front: bool,
        now: Instant,
    ) -> Option<String> {
        if front {
            return None;
        }
        let title = shorten(title);
        let Some(alert) = self.waiting.iter_mut().find(|a| a.app == app) else {
            self.waiting.push(Alert {
                app: app.into(),
                window,
                title,
                times: 1,
                since: now,
                flashed: now,
                shown: now,
                dismissed: false,
            });
            return self.waiting.last().map(spoken);
        };
        let same = now.saturating_duration_since(alert.flashed) < ONE_ASKING;
        alert.flashed = now;
        // Nothing on the card changes within one asking: a title that swaps back
        // and forth would make the card flash.
        if same {
            return None;
        }
        if std::mem::take(&mut alert.dismissed) {
            alert.times = 0;
            alert.since = now;
        }
        alert.times += 1;
        alert.window = window;
        alert.title = title;
        alert.shown = now;
        Some(spoken(alert))
    }

    /// The person is in this window: whatever it wanted is answered.
    pub fn answered(&mut self, window: isize) {
        self.waiting.retain(|a| a.window != window);
    }

    /// Forgets windows that have been closed, and dismissed cards whose program
    /// has stopped flashing.
    pub fn tidy(&mut self, exists: impl Fn(isize) -> bool, now: Instant) {
        self.waiting.retain(|a| {
            exists(a.window)
                && !(a.dismissed && now.saturating_duration_since(a.flashed) >= ONE_ASKING)
        });
    }

    pub fn dismiss(&mut self, app: &str) {
        for alert in self.waiting.iter_mut().filter(|a| a.app == app) {
            alert.dismissed = true;
        }
    }

    pub fn dismiss_all(&mut self) {
        for alert in &mut self.waiting {
            alert.dismissed = true;
        }
    }

    /// The ones with a card: those that asked last, in the order they first came.
    fn chosen(&self) -> Vec<usize> {
        let mut at: Vec<usize> = (0..self.waiting.len())
            .filter(|&i| !self.waiting[i].dismissed)
            .collect();
        at.sort_by_key(|&i| std::cmp::Reverse(self.waiting[i].shown));
        at.truncate(MOST_CARDS);
        at.sort_unstable();
        at
    }

    /// Cards whose time has come to be brought up again, as told to a screen
    /// reader.
    pub fn due(&mut self, now: Instant) -> Vec<String> {
        let every = self.every;
        let mut said = Vec::new();
        for i in self.chosen() {
            let alert = &mut self.waiting[i];
            if now.saturating_duration_since(alert.shown) >= every {
                alert.shown = now;
                said.push(spoken(alert));
            }
        }
        said
    }

    pub fn cards(&self, now: Instant) -> Vec<Card> {
        self.chosen()
            .into_iter()
            .map(|i| {
                let a = &self.waiting[i];
                let mut note = Vec::new();
                if a.times > 1 {
                    note.push(format!("Asked {} times.", a.times));
                }
                match now.saturating_duration_since(a.since).as_secs() / 60 {
                    0 => {}
                    1 => note.push("Waiting 1 minute.".into()),
                    m => note.push(format!("Waiting {m} minutes.")),
                }
                Card {
                    app: a.app.clone(),
                    heading: a.heading(),
                    title: a.title.clone(),
                    note: note.join(" "),
                }
            })
            .collect()
    }

    /// How many are waiting with no room for a card.
    pub fn more(&self) -> usize {
        let open = self.waiting.iter().filter(|a| !a.dismissed).count();
        open.saturating_sub(MOST_CARDS)
    }
}

fn spoken(alert: &Alert) -> String {
    if alert.title.is_empty() {
        alert.heading()
    } else {
        format!("{}: {}", alert.heading(), alert.title)
    }
}

fn shorten(title: &str) -> String {
    let title = title.trim();
    if title.chars().count() <= MOST_TITLE {
        return title.into();
    }
    let cut: String = title.chars().take(MOST_TITLE).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn start() -> (Alerts, Instant) {
        (Alerts::new(s(60)), Instant::now())
    }

    #[test]
    fn one_card_for_a_program_however_often_it_flashes() {
        let (mut a, t) = start();
        let told = a.flash("ms-teams.exe", 1, "Sam | Teams", false, t);
        assert_eq!(
            told.as_deref(),
            Some("Teams wants your attention: Sam | Teams")
        );
        for n in 1..20 {
            // A title that changes mid-flash is not shown.
            assert_eq!(a.flash("ms-teams.exe", 1, "New!", false, t + s(n)), None);
        }
        let cards = a.cards(t + s(20));
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Sam | Teams");
        assert_eq!(cards[0].note, "");
    }

    #[test]
    fn asking_again_is_counted() {
        let (mut a, t) = start();
        a.flash("olk.exe", 1, "Inbox", false, t);
        assert!(a
            .flash("olk.exe", 2, "Reminder", false, t + s(130))
            .is_some());
        let card = &a.cards(t + s(130))[0];
        assert_eq!(card.heading, "Outlook wants your attention");
        assert_eq!(card.title, "Reminder");
        assert_eq!(card.note, "Asked 2 times. Waiting 2 minutes.");
    }

    #[test]
    fn brought_up_again_until_answered() {
        let (mut a, t) = start();
        a.flash("zoom.exe", 7, "Meeting", false, t);
        assert!(a.due(t + s(59)).is_empty());
        assert_eq!(a.due(t + s(60)).len(), 1);
        assert!(a.due(t + s(61)).is_empty());
        assert_eq!(a.due(t + s(120)).len(), 1);
        a.answered(8);
        assert_eq!(a.cards(t + s(121)).len(), 1);
        a.answered(7);
        assert!(a.cards(t + s(121)).is_empty());
        assert!(a.due(t + s(600)).is_empty());
    }

    #[test]
    fn nothing_for_the_window_in_front() {
        let (mut a, t) = start();
        assert_eq!(a.flash("zoom.exe", 7, "Meeting", true, t), None);
        assert!(a.cards(t).is_empty());
    }

    #[test]
    fn at_most_three_and_the_rest_wait() {
        let (mut a, t) = start();
        for (n, app) in ["a.exe", "b.exe", "c.exe", "d.exe", "e.exe"]
            .iter()
            .enumerate()
        {
            a.flash(app, n as isize, "", false, t + s(n as u64));
        }
        let shown: Vec<String> = a.cards(t + s(5)).into_iter().map(|c| c.app).collect();
        assert_eq!(shown, ["c.exe", "d.exe", "e.exe"]);
        assert_eq!(a.more(), 2);
        // Room made: the next in line gets a card.
        a.dismiss("d.exe");
        let shown: Vec<String> = a.cards(t + s(5)).into_iter().map(|c| c.app).collect();
        assert_eq!(shown, ["b.exe", "c.exe", "e.exe"]);
        assert_eq!(a.more(), 1);
    }

    #[test]
    fn dismissed_stays_dismissed_until_it_asks_afresh() {
        let (mut a, t) = start();
        a.flash("discord.exe", 1, "x", false, t);
        a.dismiss_all();
        assert!(a.cards(t).is_empty());
        for n in 1..30 {
            assert_eq!(a.flash("discord.exe", 1, "x", false, t + s(n)), None);
            a.tidy(|_| true, t + s(n));
        }
        assert!(a.due(t + s(100)).is_empty());
        assert!(a.flash("discord.exe", 1, "x", false, t + s(100)).is_some());
        assert_eq!(a.cards(t + s(100))[0].note, "");
    }

    #[test]
    fn closed_windows_are_forgotten() {
        let (mut a, t) = start();
        a.flash("a.exe", 1, "", false, t);
        a.tidy(|w| w != 1, t);
        assert!(a.cards(t).is_empty());
    }

    #[test]
    fn names_titles_and_times_are_kept_usable() {
        assert_eq!(program_name("MS-Teams.exe"), "Teams");
        assert_eq!(program_name("my_mail-app.exe"), "My mail app");
        assert_eq!(program_name("unknown"), "A program");
        assert_eq!(shorten(&"é".repeat(200)).chars().count(), MOST_TITLE + 1);
        assert_eq!(every(1), s(15));
        assert_eq!(every(60), s(60));
        assert_eq!(every(9000), s(600));
    }
}
