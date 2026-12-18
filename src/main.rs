mod updater;

use rune::{App, AppSpec, Chrome, Color, Cx, El, Image, ImageCache, TextStyle, col, el, text};

#[derive(Default)]
struct Kestrel {
    mascot: Option<Image>,
}

fn main() {
    let spec: AppSpec<Kestrel> = AppSpec {
        min_size: Some((360., 300.)),
        setup: Some(|state, wake| {
            state.mascot =
                Some(ImageCache::new(wake).load(&include_bytes!("../assets/mascot.png")[..]));
        }),
        ..AppSpec::new("Kestrel", (800., 540.), Kestrel::default, view)
    };
    let app = App::new(spec).chrome(Chrome {
        full_size_content: false,
        ..Chrome::default()
    });
    updater::configure(app).run();
}

fn view(state: &Kestrel, cx: &mut Cx<Kestrel>) -> El {
    let (background, foreground) = if cx.system_dark() {
        (0x1b1d23, 0xf3f4f8)
    } else {
        (0xf6f7fa, 0x222634)
    };
    let foreground = Color::srgb(foreground);
    let mut content = col()
        .w_full()
        .h_full()
        .center()
        .gap(16.)
        .fill(Color::srgb(background));
    if let Some(mascot) = &state.mascot {
        content = content.child(el().w(156.).pixels(mascot.pixels()));
    }
    content.child(
        col()
            .center()
            .gap(6.)
            .child(
                text("Kestrel")
                    .font(TextStyle::new(25., 700.))
                    .color(foreground),
            )
            .child(
                text("No tailnets connected")
                    .font(TextStyle::new(14., 400.))
                    .color(foreground.alpha(0.65)),
            ),
    )
}
