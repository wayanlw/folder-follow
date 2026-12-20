//! Embeds the app icons (assets/icon/, via assets/folder-follow.rc) into the exe,
//! so Explorer shows them and the tray can load them. From pane-pogo.

fn main() {
    println!("cargo:rerun-if-changed=assets/folder-follow.rc");
    println!("cargo:rerun-if-changed=assets/icon/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon/icon-paused.ico");
    println!("cargo:rerun-if-changed=assets/icon/icon-dark.ico");
    println!("cargo:rerun-if-changed=assets/icon/icon-paused-dark.ico");
    embed_resource::compile("assets/folder-follow.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("could not embed assets/folder-follow.rc");
}
