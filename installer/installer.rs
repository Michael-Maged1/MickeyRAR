#![windows_subsystem = "windows"]

use std::{
    env,
    fs,
    path::PathBuf,
    process::Command,
};

const PROGRAM_BYTES: &[u8] = include_bytes!("../target/release/mickey-rar.exe");
const SEVEN_ZIP_BYTES: &[u8] = include_bytes!("runtime/7z.exe");

fn registry_value(key: &str, name: &str, value: &str) {
    let _ = Command::new("reg.exe")
        .args(["ADD", key, "/v", name, "/t", "REG_SZ", "/d", value, "/f"])
        .status();
}

fn register_context_menu(executable: &PathBuf) {
    let command_store = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell";
    let executable = executable.display().to_string();
    let commands = [
        ("MickeyRAR.Compress", "Compress files", "--compress"),
        ("MickeyRAR.Add", "Compress to...", "--add"),
        ("MickeyRAR.Email", "Compress and email...", "--compress-email"),
    ];

    for (verb, label, flag) in commands {
        let verb_key = format!(r"{command_store}\{verb}");
        let command_key = format!(r"{verb_key}\command");
        registry_value(&verb_key, "", label);
        registry_value(&verb_key, "MUIVerb", label);
        registry_value(&verb_key, "MultiSelectModel", "Player");
        registry_value(&command_key, "", &format!("\"{executable}\" {flag} \"%1\""));
    }

    let target = r"HKCU\Software\Classes\AllFilesystemObjects\shell\MickeyRAR";
    registry_value(target, "MUIVerb", "Mickey RAR");
    registry_value(target, "SubCommands", "MickeyRAR.Compress;MickeyRAR.Add;MickeyRAR.Email");
    registry_value(target, "Icon", &executable);
    registry_value(target, "MultiSelectModel", "Player");
}

fn main() {
    let Some(local_app_data) = env::var_os("LOCALAPPDATA") else {
        return;
    };

    let install_dir = PathBuf::from(local_app_data).join("Programs").join("Mickey RAR");
    let executable = install_dir.join("mickey-rar.exe");
    let seven_zip = install_dir.join("7z.exe");

    if fs::create_dir_all(&install_dir).is_err() {
        return;
    }
    if fs::write(&executable, PROGRAM_BYTES).is_err() {
        return;
    }
    if fs::write(&seven_zip, SEVEN_ZIP_BYTES).is_err() {
        return;
    }
    register_context_menu(&executable);

    let _ = Command::new(&executable).spawn();
}
