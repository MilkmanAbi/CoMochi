//! The CoMochi app: one small window to choose what is on, connect an agent and
//! chat with the assistant. It holds no settings of its own: it shows and
//! changes the same files the tray and the daemon use.
//!
//! The window is a web view with one built-in page (`page.html`), which gives it
//! text scaling, high contrast and screen reader support without extra work. The
//! page asks for things by message; `requests` carries them out.

mod connect;
mod pages;
mod requests;
mod startup;
mod tasks;
mod window;

pub use requests::{eyes, setup_done, setup_finished, speak, speaks, use_assistant};
pub use window::{open, picture, Look};

/// Which part of the page to show first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab {
    /// The mochi asks what the person wants to do.
    #[default]
    Start,
    Controls,
    Connect,
    Chat,
    /// The chat, where the person chooses who answers.
    Who,
}

impl From<usize> for Tab {
    fn from(number: usize) -> Tab {
        match number {
            1 => Tab::Controls,
            2 => Tab::Connect,
            3 => Tab::Chat,
            4 => Tab::Who,
            _ => Tab::Start,
        }
    }
}

impl Tab {
    pub fn name(self) -> &'static str {
        match self {
            Tab::Start => "start",
            Tab::Controls => "controls",
            Tab::Connect => "connect",
            Tab::Chat => "chat",
            Tab::Who => "who",
        }
    }

    pub fn named(name: &str) -> Option<Tab> {
        [Tab::Start, Tab::Controls, Tab::Connect, Tab::Chat, Tab::Who]
            .into_iter()
            .find(|t| t.name() == name)
    }
}
