//! Standalone smoke test for the Rune host and headless renderer.

use rune::{col, text, AppSpec, Cx, El};

fn view(_: &(), _: &mut Cx<()>) -> El {
    let theme = rune::tok::theme(true);
    col()
        .w_full()
        .h_full()
        .center()
        .fill(theme.bg)
        .child(text("MosaicTerm").color(theme.text))
}

fn main() {
    rune::run(AppSpec::new("MosaicTerm", (800.0, 600.0), || (), view));
}
