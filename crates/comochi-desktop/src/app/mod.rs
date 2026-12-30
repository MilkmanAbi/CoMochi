//! The CoMochi app: one small window to choose what is on, connect an agent and
//! chat with the assistant. It holds no settings of its own: it shows and
//! changes the same files the tray and the daemon use.
//!
//! The window is a web view with one built-in page (`page.html`), which gives it
//! text scaling, high contrast and screen reader support without extra work. The
//! page asks for things by message; `requests` carries them out.

mod connect;
mod requests;
mod startup;
mod window;

pub use window::{open, picture, Look};

/// Which part of the page to show first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab {
    #[default]
    Controls,
    Connect,
    Chat,
}

impl From<usize> for Tab {
    fn from(number: usize) -> Tab {
        match number {
            1 => Tab::Connect,
            2 => Tab::Chat,
            _ => Tab::Controls,
        }
    }
}

impl Tab {
    pub fn name(self) -> &'static str {
        match self {
            Tab::Controls => "controls",
            Tab::Connect => "connect",
            Tab::Chat => "chat",
        }
    }

    pub fn named(name: &str) -> Option<Tab> {
        [Tab::Controls, Tab::Connect, Tab::Chat]
            .into_iter()
            .find(|t| t.name() == name)
    }
}
