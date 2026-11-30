//! Embeds the window/executable icon so the taskbar, alt-tab and Explorer all
//! show the sunburst mark instead of the generic Rust binary icon.
//!
//! Every platform's icon is generated from the same drawing by
//! `scripts/make-icon.py`; only Windows puts it in the executable, macOS and
//! Linux read theirs from the bundle or the desktop entry. The files are named
//! here anyway so a regenerated icon rebuilds whatever embeds it.

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");
    println!("cargo:rerun-if-changed=assets/AppIcon.icns");

    #[cfg(windows)]
    {
        let _ = embed_resource::compile("assets/app.rc", embed_resource::NONE);
    }
}
