//! Offline installation/repair entry; it never touches user settings or PATH.
#![forbid(unsafe_code)]

#[cfg(windows)]
fn main() {
    if let Err(code) = run() {
        eprintln!("{code}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn run() -> Result<(), String> {
    use std::path::PathBuf;
    let mut args = std::env::args_os().skip(1);
    let (mut install, mut payload) = (None, None);
    while let Some(name) = args.next() {
        let slot = if name == "--install-root" {
            &mut install
        } else if name == "--payload-root" {
            &mut payload
        } else {
            return Err("dependencies.invalid_arguments".into());
        };
        if slot.is_some() {
            return Err("dependencies.invalid_arguments".into());
        }
        let value = args
            .next()
            .filter(|value| !value.is_empty())
            .ok_or("dependencies.invalid_arguments")?;
        *slot = Some(PathBuf::from(value));
    }
    let result = linewise_bootstrap::windows_installation::prepare_installation(
        &install.ok_or("dependencies.invalid_arguments")?,
        &payload.ok_or("dependencies.invalid_arguments")?,
        &linewise_bootstrap::environment::ToolOverrides::default(),
    )?;
    println!(
        "{}",
        serde_json::to_string(&result).map_err(|_| "dependencies.manifest_invalid")?
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("dependencies.windows_only");
    std::process::exit(1);
}
