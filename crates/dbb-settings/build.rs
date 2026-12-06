//! Embeds the version resource (`FileDescription` "dbb settings") into dbb-settings.exe; see `build/version_res.rs`.

include!("../../build/version_res.rs");

fn main() {
    emit("dbb settings", "dbb-settings.exe");
}
