//! Embeds the version resource into each binary: `FileDescription` "dbb settings" into dbb-settings.exe and "dbb settings
//! (glass)" into dbb-settings-glass.exe; see `build/version_res.rs`.

include!("../../build/version_res.rs");

fn main() {
    emit_bin("dbb-settings", "dbb settings", "dbb-settings.exe");
    emit_bin(
        "dbb-settings-glass",
        "dbb settings (glass)",
        "dbb-settings-glass.exe",
    );
}
