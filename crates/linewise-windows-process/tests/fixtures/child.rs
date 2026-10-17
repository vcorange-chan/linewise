#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use linewise_core::native_stage::NativeExecutionProcesses;
    use linewise_windows_process::{capture_current_identity, OwnedJobChild, SpawnSpec};
    use std::{
        io::{BufRead, Write},
        path::{Path, PathBuf},
    };
    fn write_json(path: &Path, value: serde_json::Value) {
        let part = path.with_extension("part");
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .unwrap();
        output
            .write_all(&serde_json::to_vec(&value).unwrap())
            .unwrap();
        output.sync_all().unwrap();
        std::fs::rename(part, path).unwrap();
    }
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    match arguments[0].to_str().unwrap() {
        "echo" => {
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line).unwrap();
            let values: Vec<_> = arguments
                .iter()
                .skip(1)
                .map(|v| v.to_str().unwrap())
                .collect();
            let body =
                serde_json::to_vec(&serde_json::json!({"arguments":values,"input":line})).unwrap();
            std::io::stdout().write_all(&body).unwrap();
        }
        "leaf" => {
            write_json(
                Path::new(&arguments[1]),
                serde_json::to_value(capture_current_identity().unwrap()).unwrap(),
            );
            loop {
                std::thread::park();
            }
        }
        "exit-marker" => {
            std::fs::write(&arguments[1], b"unexpected descendant executed").unwrap();
        }
        "attempt-spawn" => {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("exit-marker")
                .arg(&arguments[1])
                .status();
            // Either creation is refused or the kernel terminates the excess
            // process before its primary thread can execute. No exact errno.
            println!("{}", result.is_ok_and(|v| v.success()));
        }
        "owner" => {
            let state = PathBuf::from(&arguments[1]);
            let leaf = PathBuf::from(&arguments[2]);
            let resume = arguments[3] == "running";
            let mut spec = SpawnSpec::new(std::env::current_exe().unwrap());
            spec.arg("leaf").arg(leaf);
            let mut child = OwnedJobChild::spawn_suspended(&spec).unwrap();
            let domain = NativeExecutionProcesses {
                coordinator: capture_current_identity().unwrap(),
                runner: child.identity().clone(),
            };
            assert_ne!(domain.coordinator.pid, domain.runner.pid);
            write_json(&state, serde_json::to_value(domain).unwrap());
            if resume {
                child.resume().unwrap();
            }
            loop {
                std::thread::park();
            }
        }
        _ => panic!("unknown controlled fixture mode"),
    }
}
