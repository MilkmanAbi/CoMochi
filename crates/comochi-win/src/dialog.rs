//! Questions for the person: in the mochi's own look, or as native task dialogs
//! in high contrast and wherever that cannot be shown.
//!
//! The dialog belongs to the daemon, which no agent may drive. The program that
//! shows it needs the common controls v6 manifest.

use comochi_core::approval::{Answer, Question};
use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, S_OK, WPARAM};
use windows::Win32::UI::Controls::{
    TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOG_BUTTON,
    TASKDIALOG_NOTIFICATIONS, TDF_ALLOW_DIALOG_CANCELLATION, TDN_CREATED, TD_WARNING_ICON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetForegroundWindow, SetWindowPos, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
};

const SESSION: i32 = 101;
const ALWAYS: i32 = 102;
const DENY: i32 = 103;

struct Text {
    heading: String,
    body: String,
    /// (answer button, label); the refusal is added after them.
    yes: &'static [(i32, &'static str)],
    no: &'static str,
}

/// A program as people call it, not as its file is called.
fn called(app: &str) -> &str {
    const NAMES: [(&str, &str); 14] = [
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("vivaldi", "Vivaldi"),
        ("explorer", "File Explorer"),
        ("winword", "Word"),
        ("excel", "Excel"),
        ("powerpnt", "PowerPoint"),
        ("outlook", "Outlook"),
        ("olk", "Outlook"),
        ("ms-teams", "Teams"),
        ("whatsapp.root", "WhatsApp"),
    ];
    NAMES
        .iter()
        .find(|(file, _)| file.eq_ignore_ascii_case(app))
        .map_or(app, |(_, name)| name)
}

fn text(question: &Question) -> Text {
    const ALLOW: &[(i32, &str)] = &[(SESSION, "Allow for now"), (ALWAYS, "Always allow")];
    match question {
        Question::App { app, view_only } => Text {
            heading: if *view_only {
                format!("Let an agent look at {}?", called(app))
            } else {
                format!("Let an agent control {}?", called(app))
            },
            body: if *view_only {
                "It will be able to read what this app shows and take pictures of its window. \
                 It will not click or type in it."
                    .into()
            } else {
                "It will be able to read what this app shows, take pictures of its window, \
                 click and type in it."
                    .into()
            },
            yes: ALLOW,
            no: "Deny",
        },
        Question::PowerSettings { detail } => Text {
            heading: "Let CoMochi change power settings?".into(),
            body: detail.clone(),
            yes: ALLOW,
            no: "Deny",
        },
        Question::Risky { app, what } => Text {
            // "press ..." as the start of a sentence.
            heading: {
                let mut rest = what.chars();
                let first = rest.next().map(|c| c.to_ascii_uppercase());
                format!(
                    "{}{} in {}?",
                    first.unwrap_or_default(),
                    rest.as_str(),
                    called(app)
                )
            },
            body: "CoMochi was asked to do this. It may not be possible to undo, so it is asking \
                   you first."
                .into(),
            yes: &[(SESSION, "Yes, this once")],
            no: "No",
        },
        Question::Resume => Text {
            heading: "You stopped the agent. Let it continue?".into(),
            body: "It will not click or type until you allow it.".into(),
            yes: &[(SESSION, "Let it continue")],
            no: "Keep it stopped",
        },
    }
}

unsafe extern "system" fn on_event(
    window: HWND,
    message: TASKDIALOG_NOTIFICATIONS,
    _: WPARAM,
    _: LPARAM,
    _: isize,
) -> HRESULT {
    if message == TDN_CREATED {
        unsafe {
            let _ = SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE,
            );
            let _ = SetForegroundWindow(window);
        }
    }
    S_OK
}

/// Blocks until the person answers. Closing the dialog, or failing to show it,
/// counts as a refusal.
pub fn ask(question: &Question) -> Answer {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let text = text(question);
    if !crate::access::high_contrast() {
        let buttons: Vec<(i32, &str)> = text.yes.iter().copied().chain([(DENY, text.no)]).collect();
        let asked = crate::ask::ask(&crate::ask::Ask {
            heading: &text.heading,
            body: &text.body,
            buttons: &buttons,
        });
        match asked {
            Some(SESSION) => return Answer::Session,
            Some(ALWAYS) => return Answer::Always,
            Some(_) => return Answer::Deny,
            None => {}
        }
    }
    let title = wide("CoMochi");
    let heading = wide(&text.heading);
    let body = wide(&text.body);
    let choices: Vec<(i32, Vec<u16>)> = text
        .yes
        .iter()
        .copied()
        .chain([(DENY, text.no)])
        .map(|(id, label)| (id, wide(label)))
        .collect();
    let buttons = choices
        .iter()
        .map(|(id, label)| TASKDIALOG_BUTTON {
            nButtonID: *id,
            pszButtonText: PCWSTR(label.as_ptr()),
        })
        .collect::<Vec<_>>();
    let config = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 {
            pszMainIcon: TD_WARNING_ICON,
        },
        pszMainInstruction: PCWSTR(heading.as_ptr()),
        pszContent: PCWSTR(body.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        // A stray Enter must never say yes.
        nDefaultButton: DENY,
        pfCallback: Some(on_event),
        ..Default::default()
    };
    let mut pressed = 0;
    match unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, None) } {
        Ok(()) if pressed == SESSION => Answer::Session,
        Ok(()) if pressed == ALWAYS => Answer::Always,
        _ => Answer::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_go_by_the_names_people_know() {
        let question = Question::Risky {
            app: "msedge".into(),
            what: "press \"Place order\"".into(),
        };
        assert_eq!(text(&question).heading, "Press \"Place order\" in Edge?");
        assert_eq!(called("garden"), "garden");
    }
}
