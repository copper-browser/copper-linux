//! The passkey sheet (Bitwarden passkeys, `copper_shell_core::forms::passkeys`):
//! before a vault passkey signs anyone in, or a new one is saved, a sheet
//! on the window names the site and the account — "Sign in to example.com
//! with your Bitwarden passkey (ada)" — with Cancel and Sign In. Several
//! passkeys for the site are a chooser: one button per account, under
//! "Sign in to example.com"; the click is the confirmation. Cancel (or
//! Escape, or closing the sheet) refuses.

use crate::shell::{GtkShell, Shell};
use copper_shell_core::forms::{PasskeyAnswer, PasskeyAsk};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;

/// A response label as written: adw reads `_` as a mnemonic mark.
fn literal(label: &str) -> String {
    label.replace('_', "__")
}

/// Ask; `answer` is called once.
pub fn ask(shell: &Shell, ask: PasskeyAsk, answer: Box<dyn FnOnce(PasskeyAnswer)>) {
    let rows = ask.rows();
    let dialog = if rows.len() == 1 {
        let d = adw::AlertDialog::new(Some(&ask.sentence(0)), None);
        d.add_response("cancel", "Cancel");
        d.add_response("use0", ask.allow());
        d.set_response_appearance("use0", adw::ResponseAppearance::Suggested);
        d
    } else {
        let d = adw::AlertDialog::new(
            Some(&format!("Sign in to {}", ask.site)),
            Some("Choose the Bitwarden passkey to use."),
        );
        for (i, row) in rows.iter().enumerate() {
            d.add_response(&format!("use{i}"), &literal(row));
        }
        d.add_response("cancel", "Cancel");
        d
    };
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let answer = RefCell::new(Some(answer));
    dialog.connect_response(None, move |_, response| {
        let Some(answer) = answer.borrow_mut().take() else {
            return;
        };
        let chosen = response
            .strip_prefix("use")
            .and_then(|n| n.parse::<usize>().ok());
        answer(match chosen {
            Some(i) => PasskeyAnswer::Use(i),
            None => PasskeyAnswer::Cancel,
        });
    });
    dialog.present(Some(shell.window()));
}
