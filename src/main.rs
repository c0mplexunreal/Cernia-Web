use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

fn make_executable(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(perms.mode() | 0o111);
        let _ = fs::set_permissions(path, perms);
    }
}

fn main() {
    let bin = Path::new("./cernia-server");
    if !bin.is_file() {
        eprintln!("Missing ./cernia-server binary in container root.");
        std::process::exit(1);
    }
    make_executable(bin);

    if let Ok(entries) = fs::read_dir("bin") {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                make_executable(&path);
            }
        }
    }

    let mut cmd = Command::new(bin);
    if let Ok(cwd) = env::current_dir() {
        let mut paths = vec![cwd.join("bin")];
        if let Some(existing) = env::var_os("PATH") {
            paths.extend(env::split_paths(&existing));
        }
        if let Ok(joined) = env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }

    let err = cmd.exec();
    eprintln!("Failed to exec ./cernia-server: {err}");
    std::process::exit(1);
}
