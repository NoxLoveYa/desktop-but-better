//! Embeds the version resource (`FileDescription` "dbb") into dbb.exe; see `build/version_res.rs`.

include!("../../build/version_res.rs");

fn main() {
    emit("dbb", "dbb.exe");
}
