//! Command line of glass-lab: the options and their parsing.

use std::path::PathBuf;

pub(crate) struct Args {
    pub(crate) out: PathBuf,
    pub(crate) backends: wgpu::Backends,
    pub(crate) image: Option<String>,
    pub(crate) no_wallpaper: bool,
    pub(crate) sets: Vec<(String, String)>,
    pub(crate) bench: bool,
    pub(crate) no_render: bool,
    pub(crate) quiet_diagnose: bool,
    pub(crate) appearance_sweep: bool,
    pub(crate) layers: bool,
    pub(crate) overlay: bool,
}

pub(crate) fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        // Next to Cargo.toml, whatever the current directory is (like glass-preview).
        out: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out"),
        // The libraries are DX12-only (docs/code-structure.md, "Owner decisions"); Vulkan is opt-in.
        backends: wgpu::Backends::DX12,
        image: None,
        no_wallpaper: false,
        sets: Vec::new(),
        bench: false,
        no_render: false,
        quiet_diagnose: false,
        appearance_sweep: false,
        layers: false,
        overlay: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--out" => args.out = PathBuf::from(value("--out")?),
            "--backend" => {
                args.backends = match value("--backend")?.as_str() {
                    "vulkan" => wgpu::Backends::VULKAN,
                    "dx12" => wgpu::Backends::DX12,
                    other => return Err(format!("unknown backend {other}")),
                }
            }
            "--image" => args.image = Some(value("--image")?),
            "--no-wallpaper" => args.no_wallpaper = true,
            "--set" => {
                let v = value("--set")?;
                let (k, val) = v.split_once('=').ok_or("--set wants name=value")?;
                args.sets.push((k.to_string(), val.to_string()));
            }
            "--bench" => args.bench = true,
            "--no-render" => args.no_render = true,
            "--quiet-diagnose" => args.quiet_diagnose = true,
            "--appearance-sweep" => args.appearance_sweep = true,
            "--layers" => args.layers = true,
            "--overlay" => args.overlay = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}
