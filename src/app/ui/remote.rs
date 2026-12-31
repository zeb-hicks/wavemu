//! Toolbar controls for the public VM, and the message which logs in to it.

use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::{ClipboardItem, Context, Div, IntoElement, div, prelude::*, px};

use crate::app::{WaveApp, public_vm::Connection, remote::Control, theme::Palette};

pub(super) fn auth_button(app: &WaveApp, cx: &mut Context<WaveApp>) -> Button {
    let button = Button::new("auth").debug_selector(|| "auth".into());
    match app.public_vm.connection {
        Connection::Offline => button
            .label("Log in")
            .tooltip("Log in to the public VM through Twitch chat")
            .on_click(cx.listener(|this, _, _, cx| this.log_in(cx))),
        Connection::Connecting | Connection::Challenged(_) => button
            .label("Cancel login")
            .on_click(cx.listener(|this, _, _, cx| this.cancel_log_in(cx))),
        Connection::LoggedIn => button.label("Logged in").disabled(true),
    }
}

pub(super) fn upload_button(app: &WaveApp, cx: &mut Context<WaveApp>) -> Button {
    let label = match app.public_vm.upload {
        None => "Upload".to_owned(),
        Some((_, 0)) => "Uploading".to_owned(),
        Some((done, total)) => format!("Uploading {done}/{total} banks"),
    };
    Button::new("upload")
        .debug_selector(|| "upload".into())
        .label(label)
        .tooltip("Replace the program on your public core with this one and run it")
        .disabled(!app.public_vm.is_ready())
        .on_click(cx.listener(|this, _, _, cx| this.upload(cx)))
}

pub(super) fn menu(app: &WaveApp, cx: &mut Context<WaveApp>) -> impl IntoElement {
    let ready = app.public_vm.is_ready();
    let app = cx.weak_entity();
    Button::new("remote")
        .debug_selector(|| "remote".into())
        .label("Remote")
        .tooltip("Control your core on the public VM")
        .disabled(!ready)
        .dropdown_menu(move |mut menu, _, _| {
            for control in Control::ALL {
                let app = app.clone();
                menu = menu.item(
                    PopupMenuItem::new(control.label()).on_click(move |_, _, cx| {
                        let _ = app.update(cx, |app, cx| app.control_public_vm(control, cx));
                    }),
                );
            }
            let app = app.clone();
            menu.separator()
                .item(PopupMenuItem::new("Log out").on_click(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| app.log_out(cx));
                }))
        })
}

/// Shown until the message is seen in chat.
pub(super) fn challenge(app: &WaveApp, palette: &Palette) -> Option<Div> {
    let Connection::Challenged(message) = &app.public_vm.connection else {
        return None;
    };
    let copied = message.clone();
    Some(
        div()
            .debug_selector(|| "auth-challenge".into())
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border)
            .child("To log in, paste this into the stream's Twitch chat:")
            .child(
                div()
                    .px_2()
                    .border(px(1.))
                    .border_color(palette.input_border)
                    .child(message.clone()),
            )
            .child(
                Button::new("copy-challenge")
                    .debug_selector(|| "copy-challenge".into())
                    .label("Copy")
                    .primary()
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    }),
            ),
    )
}
