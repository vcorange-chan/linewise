//! Explicit installation/repair entry. Models are optional; tool preparation is offline.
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
    use linewise_bootstrap::model_provisioning::{self, PrepareRequest};
    use std::{
        collections::BTreeMap,
        io::Write,
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
    };
    let mut args = std::env::args_os().skip(1);
    let (mut install, mut payload, mut models, mut settings, mut cancel_file) =
        (None, None, None, None, None);
    let (mut prepare_models, mut download, mut models_only) = (false, false, false);
    let mut search_directories = Vec::new();
    while let Some(name) = args.next() {
        if name == "--prepare-models" {
            prepare_models = true;
            continue;
        }
        if name == "--download-models" {
            download = true;
            continue;
        }
        if name == "--models-only" {
            models_only = true;
            prepare_models = true;
            continue;
        }
        let value = args
            .next()
            .filter(|value| !value.is_empty())
            .ok_or("dependencies.invalid_arguments")?;
        if name == "--search-directory" {
            search_directories.push(PathBuf::from(value));
            continue;
        }
        let slot = if name == "--install-root" {
            &mut install
        } else if name == "--payload-root" {
            &mut payload
        } else if name == "--model-root" {
            &mut models
        } else if name == "--settings-file" {
            &mut settings
        } else if name == "--cancel-file" {
            &mut cancel_file
        } else {
            return Err("dependencies.invalid_arguments".into());
        };
        if slot.is_some() {
            return Err("dependencies.invalid_arguments".into());
        }
        *slot = Some(PathBuf::from(value));
    }
    let install = install.ok_or("dependencies.invalid_arguments")?;
    if !models_only {
        let result = linewise_bootstrap::windows_installation::prepare_installation(
            &install,
            &payload.ok_or("dependencies.invalid_arguments")?,
            &linewise_bootstrap::environment::ToolOverrides::default(),
        )?;
        println!(
            "{}",
            serde_json::to_string(&result).map_err(|_| "dependencies.manifest_invalid")?
        );
    }
    if prepare_models {
        let selected: BTreeMap<String, PathBuf> = settings
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| {
                value
                    .get("preferences")
                    .and_then(serde_json::Value::as_object)
                    .cloned()
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|(key, _)| {
                model_provisioning::catalog()
                    .iter()
                    .any(|spec| spec.preference == key)
            })
            .filter_map(|(key, value)| {
                value
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .map(|text| (key, PathBuf::from(text)))
            })
            .collect();
        let request = PrepareRequest {
            model_root: models.unwrap_or_else(|| install.join("models")),
            selected,
            search_directories,
            download,
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let watcher = cancel_file.map(|path| {
            let cancel = cancelled.clone();
            let done = finished.clone();
            std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    if path.is_file() {
                        cancel.store(true, Ordering::Relaxed);
                        break;
                    }
                    println!("MODEL_HEARTBEAT");
                    let _ = std::io::stdout().flush();
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            })
        });
        let outcome = model_provisioning::prepare(&install, &request, cancelled, |event| {
            // A stable small protocol consumed by the installer's progress page.
            println!(
                "MODEL_PROGRESS|{}|{}|{}|{}|{}",
                event.downloaded,
                event.total,
                event.purpose,
                event.state,
                event.code.as_deref().unwrap_or("")
            );
            let _ = std::io::stdout().flush();
        });
        finished.store(true, Ordering::Relaxed);
        if let Some(watcher) = watcher {
            let _ = watcher.join();
        }
        match outcome {
            Ok(manifest) => println!(
                "{}",
                serde_json::to_string(&manifest).map_err(|_| "models.metadata_invalid")?
            ),
            Err(code) => eprintln!("{code}"),
        }
        // Missing, failed or cancelled models do not fail basic installation.
    }
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    eprintln!("dependencies.windows_only");
    std::process::exit(1);
}
