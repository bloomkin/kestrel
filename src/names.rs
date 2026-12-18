use crate::{
    Kestrel, Profile,
    ui::{button, label},
};
use rune::{Color, El, TextEdit, TextStyle, Tx, col, row, text_input};

pub struct Names {
    index: Option<usize>,
    device: TextEdit,
    alias: TextEdit,
    invalid: bool,
}

impl Names {
    pub fn new() -> Self {
        let hostname = gethostname::gethostname().to_string_lossy().into_owned();
        let short = hostname.split('.').next().unwrap_or_default();
        Self {
            index: None,
            device: TextEdit::new(short),
            alias: TextEdit::new(""),
            invalid: false,
        }
    }

    pub fn rename(index: usize, profile: &Profile) -> Self {
        Self {
            index: Some(index),
            device: TextEdit::new(""),
            alias: TextEdit::new(profile.alias.as_deref().unwrap_or_default()),
            invalid: false,
        }
    }

    pub fn view(&self, fg: Color) -> El {
        let adding = self.index.is_none();
        let muted = fg.alpha(0.7);
        let field = |key: &'static str, edit: &TextEdit| {
            text_input(edit, TextStyle::new(14., 400.))
                .key(key)
                .label(key)
                .single_line()
                .color(fg)
                .w_full()
                .padding(10.)
                .fill(fg.alpha(0.08))
                .radius(8.)
                .on_submit(submit)
        };
        let mut form = col().w(416.).gap(10.).child(label(
            if adding {
                "Add Tailnet"
            } else {
                "Rename Tailnet"
            },
            22.,
            700.,
            fg,
        ));
        if adding {
            form = form
                .child(label("Device name", 13., 600., fg))
                .child(
                    field("Device name", &self.device)
                        .on_edit_opt(|s: &mut Kestrel| s.names.as_mut().map(|n| &mut n.device)),
                )
                .child(label(
                    if self.invalid {
                        "Use 1–63 letters, digits or interior hyphens."
                    } else {
                        "How this Mac appears on this tailnet."
                    },
                    12.,
                    400.,
                    if self.invalid {
                        Color::srgb(0xe45463)
                    } else {
                        muted
                    },
                ));
        }
        form.child(label("Tailnet name", 13., 600., fg))
            .child(
                field("Tailnet name", &self.alias)
                    .placeholder("Personal or Work", muted)
                    .on_edit_opt(|s: &mut Kestrel| s.names.as_mut().map(|n| &mut n.alias)),
            )
            .child(label(
                "Only shown in Kestrel. Leave blank to use the domain.",
                12.,
                400.,
                muted,
            ))
            .child(
                row()
                    .w_full()
                    .gap(10.)
                    .child(rune::spacer())
                    .child(button("Cancel", fg, false, |s, _| s.names = None))
                    .child(button(
                        if adding { "Sign In" } else { "Save" },
                        fg,
                        true,
                        submit,
                    )),
            )
    }
}

fn submit(app: &mut Kestrel, tx: &mut Tx) {
    let Some(names) = app.names.as_mut() else {
        return;
    };
    let alias = names.alias.text.trim();
    let alias = (!alias.is_empty()).then(|| alias.to_owned());
    if let Some(i) = names.index {
        app.profiles[i].alias = alias;
        app.save();
    } else {
        let device = names.device.text.trim();
        if device.is_empty()
            || device.len() > 63
            || device.starts_with('-')
            || device.ends_with('-')
            || !device
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            names.invalid = true;
            tx.focus("Device name", true);
            return;
        }
        app.profiles.push(Profile {
            device: Some(device.to_owned()),
            alias,
            ..Default::default()
        });
        app.connect(app.profiles.len() - 1, true);
    }
    app.names = None;
}
