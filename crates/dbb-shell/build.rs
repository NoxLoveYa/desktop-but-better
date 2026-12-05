//! Embeds the version resource (`FileDescription` "dbb shell") into dbb-shell.exe; see `build/version_res.rs`.

include!("../../build/version_res.rs");

fn main() {
    emit("dbb shell", "dbb-shell.exe");
}
