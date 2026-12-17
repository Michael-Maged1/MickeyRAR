#![windows_subsystem = "windows"]

use slint::{slint, ComponentHandle, Timer, TimerMode};
use std::{env, fs, path::PathBuf, process::Command, rc::Rc, time::Duration};
use std::os::windows::process::CommandExt;

#[path = "../src/winicon.rs"]
mod winicon;

const CREATE_NO_WINDOW: u32 = 0x08000000;

fn center_window(window: &slint::Window) {
    use slint::PhysicalPosition;
    unsafe extern "system" { fn GetSystemMetrics(index: i32) -> i32; }
    let (screen_width, screen_height) = unsafe { (GetSystemMetrics(0), GetSystemMetrics(1)) };
    let size = window.size();
    let scale = window.scale_factor().max(1.0);
    let w = if size.width > 0 { size.width as i32 } else { (420.0 * scale).round() as i32 };
    let h = if size.height > 0 { size.height as i32 } else { (150.0 * scale).round() as i32 };
    let x = ((screen_width - w) / 2).max(0);
    let y = ((screen_height - h) / 2).max(0);
    window.set_position(PhysicalPosition::new(x, y));
}

slint! {
    export component InstallerWindow inherits Window {
        title: "Mickey RAR";
        icon: @image-url("../assets/icon-window.png");
        width: 420px;
        height: 150px;
        background: #17191b;
        in-out property <float> progress: 0.0;

        Rectangle {
            x: 18px;
            y: 18px;
            width: 38px;
            height: 38px;
            border-radius: 9px;
            background: #e8573f;
            Image { source: @image-url("../assets/icon.png"); width: 38px; height: 38px; image-fit: contain; }
        }
        Text { x: 68px; y: 20px; text: "Mickey RAR"; color: #f4f7ef; font-size: 20px; font-weight: 700; }
        Text { x: 68px; y: 51px; text: "Installing Mickey RAR..."; color: #a8b1aa; font-size: 12px; }
        Rectangle {
            x: 18px;
            y: 98px;
            width: parent.width - 36px;
            height: 8px;
            border-radius: 4px;
            background: #303638;
            Rectangle {
                x: parent.width - root.progress * parent.width;
                width: root.progress * parent.width;
                height: parent.height;
                border-radius: 4px;
                background: #e8573f;
            }
        }
    }
}

const ARCHIVE_EXTENSIONS: [&str; 14] = [
    ".zip", ".rar", ".7z", ".tar", ".gz", ".bz2", ".xz", ".iso", ".cab", ".wim", ".tgz", ".tbz2", ".txz", ".z",
];

const PROGRAM_BYTES: &[u8] = include_bytes!("../target/release/mickey-rar.exe");
const SEVEN_ZIP_BYTES: &[u8] = include_bytes!("runtime/7z.exe");
const SEVEN_ZIP_DLL_BYTES: &[u8] = include_bytes!("runtime/7z.dll");
const SEVEN_ZIP_SFX_BYTES: &[u8] = include_bytes!("runtime/7z.sfx");
const UNINSTALLER_BYTES: &[u8] = include_bytes!("../target/release/mickey-rar-uninstaller.exe");
const ICON_BYTES: &[u8] = include_bytes!("../assets/icon.ico");

fn registry_value(key: &str, name: &str, value: &str) {
    let mut command = Command::new("reg.exe");
    command.creation_flags(CREATE_NO_WINDOW);
    command.args(["ADD", key]);
    if name.is_empty() { command.arg("/ve"); } else { command.args(["/v", name]); }
    let _ = command.args(["/t", "REG_SZ", "/d", value, "/f"]).status();
}

fn registry_dword(key: &str, name: &str, value: u32) {
    let mut command = Command::new("reg.exe");
    command.creation_flags(CREATE_NO_WINDOW);
    let _ = command
        .args(["ADD", key, "/v", name, "/t", "REG_DWORD", "/d", &value.to_string(), "/f"])
        .status();
}

fn registry_delete(key: &str) {
    let mut command = Command::new("reg.exe");
    command.creation_flags(CREATE_NO_WINDOW);
    let _ = command.args(["DELETE", key, "/f"]).status();
}

fn registry_delete_value(key: &str, name: &str) {
    let mut command = Command::new("reg.exe");
    command.creation_flags(CREATE_NO_WINDOW);
    let _ = command.args(["DELETE", key, "/v", name, "/f"]).status();
}

/// Downloads carry the mark-of-the-web and Windows then asks "Do you want to
/// open this file?" before launching the archiver. Adding our extensions to the
/// per-user low-risk list removes that prompt for archives only, and the list
/// is merged so an existing policy is preserved.
fn trust_archive_file_types(extensions: &[&str]) {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\Associations";
    let existing = {
        let mut command = Command::new("reg.exe");
        command.creation_flags(CREATE_NO_WINDOW);
        match command.args(["QUERY", key, "/v", "LowRiskFileTypes"]).output() {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout).to_string();
                text.split("REG_SZ").nth(1).unwrap_or("").trim().to_string()
            }
            _ => String::new(),
        }
    };

    let mut list: Vec<String> = existing
        .split(';')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let mut added = false;
    for ext in extensions {
        if !list.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
            list.push((*ext).to_string());
            added = true;
        }
    }
    if added {
        registry_value(key, "LowRiskFileTypes", &list.join(";"));
    }
}

fn is_elevated() -> bool {
    let mut command = Command::new("fltmc");
    command.creation_flags(CREATE_NO_WINDOW);
    command.output().map(|output| output.status.success()).unwrap_or(false)
}

fn relaunch_as_admin() -> Result<(), Box<dyn std::error::Error>> {
    let current = env::current_exe()?;
    let escaped = current.display().to_string().replace('\'', "''");
    let command = format!("Start-Process -FilePath '{}' -Verb RunAs", escaped);
    let mut powershell = Command::new("powershell.exe");
    powershell.creation_flags(CREATE_NO_WINDOW);
    let _ = powershell.args(["-NoProfile", "-Command", &command])
        .status()?;
    Ok(())
}

fn register_context_menu(executable: &PathBuf) {
    // Clean up the machine-wide capability record written by older installers.
    // The current installer registers capabilities only under HKCU, preventing
    // duplicate rows for Mickey RAR in Windows 11's Default apps page.
    registry_delete(r"HKLM\Software\MickeyRAR\Capabilities");
    registry_delete_value(r"HKLM\Software\RegisteredApplications", "MickeyRAR");

    for old_key in [
        r"HKLM\Software\Classes\*\shell\MickeyRAR",
        r"HKLM\Software\Classes\Directory\shell\MickeyRAR",
        r"HKCU\Software\Classes\*\shell\MickeyRAR",
        r"HKCU\Software\Classes\Directory\shell\MickeyRAR",
        r"HKCU\Software\Classes\AllFilesystemObjects\shell\MickeyRAR",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\MickeyRAR.Open",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\MickeyRAR.Add",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\MickeyRAR.Compress",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\MickeyRAR.Email",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\MickeyRAR.ExtractHere",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\MickeyRAR.ExtractToFolder",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell\MickeyRAR.ExtractTo",
    ] { registry_delete(old_key); }
    let command_store = r"HKLM\Software\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell";
    let executable_str = executable.display().to_string();
    let install_dir = executable.parent().unwrap_or(std::path::Path::new("."));
    let icon_file = install_dir.join("icon.ico");
    let icon_val = if icon_file.is_file() {
        format!("\"{}\"", icon_file.display())
    } else {
        format!("\"{executable_str}\",0")
    };

    let archive_applies_to = ARCHIVE_EXTENSIONS
        .iter()
        .map(|ext| format!("System.FileExtension:=\"{ext}\""))
        .collect::<Vec<_>>()
        .join(" OR ");

    // Clean, organized context menu verbs without repeating the program name.
    // Archive-only actions use AppliesTo so they only appear on archive files,
    // while Compress actions appear on all files, folders, and multi-selections.
    let commands: [(&str, &str, &str, bool); 7] = [
        ("MickeyRAR.Open", "Open", "", true),
        ("MickeyRAR.ExtractHere", "Extract here", "--extract-here", true),
        ("MickeyRAR.ExtractToFolder", "Extract to folder", "--extract-to-folder", true),
        ("MickeyRAR.ExtractTo", "Extract to...", "--extract-to", true),
        ("MickeyRAR.Compress", "Compress files", "--compress", false),
        ("MickeyRAR.Add", "Compress to...", "--add", false),
        ("MickeyRAR.Email", "Compress and email...", "--compress-email", false),
    ];
    for (verb, label, flag, archives_only) in commands {
        let verb_key = format!(r"{command_store}\{verb}");
        let command_key = format!(r"{verb_key}\command");
        registry_value(&verb_key, "", label);
        registry_value(&verb_key, "MUIVerb", label);
        registry_value(&verb_key, "Icon", &icon_val);
        registry_value(&verb_key, "MultiSelectModel", "Player");
        if archives_only {
            registry_value(&verb_key, "AppliesTo", &archive_applies_to);
        } else {
            registry_delete_value(&verb_key, "AppliesTo");
        }
        let cmd = if flag.is_empty() {
            format!("\"{executable_str}\" \"%1\"")
        } else {
            format!("\"{executable_str}\" {flag} \"%1\"")
        };
        registry_value(&command_key, "", &cmd);
    }

    // Register once on AllFilesystemObjects so files, folders, and mixed
    // file+folder multi-selections all work seamlessly without duplicates.
    let target = r"HKLM\Software\Classes\AllFilesystemObjects\shell\MickeyRAR";
    registry_value(target, "MUIVerb", "Mickey RAR");
    registry_value(
        target,
        "SubCommands",
        "MickeyRAR.Open;MickeyRAR.ExtractHere;MickeyRAR.ExtractToFolder;MickeyRAR.ExtractTo;|;MickeyRAR.Compress;MickeyRAR.Add;MickeyRAR.Email",
    );
    registry_value(target, "Icon", &icon_val);
    registry_value(target, "MultiSelectModel", "Player");

    let extensions = ARCHIVE_EXTENSIONS;

    for base in [r"HKLM\Software\Classes", r"HKCU\Software\Classes"] {
        let prog_id = format!(r"{base}\MickeyRAR.Archive");
        registry_value(&prog_id, "", "Mickey RAR Archive");
        registry_value(&prog_id, "FriendlyTypeName", "Mickey RAR Archive");
        // FTA_OpenIsSafe (0x00010000) prevents Windows "Open File - Security Warning" prompts for archives
        registry_dword(&prog_id, "EditFlags", 0x00010000);
        registry_value(&format!(r"{prog_id}\DefaultIcon"), "", &icon_val);
        registry_value(&format!(r"{prog_id}\Application"), "ApplicationName", "Mickey RAR");
        registry_value(&format!(r"{prog_id}\Application"), "ApplicationDescription", "Mickey RAR classic archive manager");
        registry_value(&format!(r"{prog_id}\Application"), "ApplicationIcon", &icon_val);
        registry_value(&format!(r"{prog_id}\shell"), "", "open");
        registry_value(&format!(r"{prog_id}\shell\open"), "", "Open with Mickey RAR");
        registry_value(&format!(r"{prog_id}\shell\open"), "FriendlyAppName", "Mickey RAR");
        registry_value(&format!(r"{prog_id}\shell\open"), "Icon", &icon_val);
        registry_value(&format!(r"{prog_id}\shell\open\command"), "", &format!("\"{executable_str}\" \"%1\""));

        for ext in &extensions {
            let ext_key = format!(r"{base}\{ext}");
            // Register as a handler without replacing the user's existing
            // default app. Windows protects that choice with UserChoice.
            let ext_open = format!(r"{ext_key}\OpenWithProgids");
            registry_value(&ext_open, "MickeyRAR.Archive", "");
        }
    }

    // Advertise the app to Explorer. Do not delete UserChoice: Windows owns
    // and hashes it, and the user must make the default-app choice themselves.
    for ext in &extensions {
        registry_value(
            &format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{ext}\OpenWithProgids"),
            "MickeyRAR.Archive",
            "",
        );
    }

    // Register Capabilities once per user. Registering the same name under
    // both HKLM and HKCU makes Windows 11 display duplicate Mickey RAR rows.
    for base in [r"HKCU\Software"] {
        let cap = format!(r"{base}\MickeyRAR\Capabilities");
        registry_value(&cap, "ApplicationName", "Mickey RAR");
        registry_value(&cap, "ApplicationDescription", "Mickey RAR classic archive manager");
        registry_value(&cap, "ApplicationIcon", &icon_val);
        for ext in &extensions {
            registry_value(&format!(r"{cap}\FileAssociations"), ext, "MickeyRAR.Archive");
        }
        registry_value(&format!(r"{base}\RegisteredApplications"), "MickeyRAR", r"Software\MickeyRAR\Capabilities");
    }

    // Keep Applications\mickey-rar.exe for FriendlyAppName / icon resolution, but set
    // NoOpenWith and drop SupportedTypes so Windows 11 doesn't list a second duplicate
    // "Mickey RAR" entry under "More options" alongside MickeyRAR.Archive.
    for base in [r"HKLM\Software\Classes\Applications", r"HKCU\Software\Classes\Applications"] {
        let app_entry = format!(r"{base}\mickey-rar.exe");
        registry_delete(&format!(r"{app_entry}\SupportedTypes"));
        registry_value(&app_entry, "FriendlyAppName", "Mickey RAR");
        registry_value(&app_entry, "NoOpenWith", "");
        registry_dword(&app_entry, "EditFlags", 0x00010000);
        registry_value(&format!(r"{app_entry}\DefaultIcon"), "", &icon_val);
        registry_value(&format!(r"{app_entry}\shell\open"), "FriendlyAppName", "Mickey RAR");
        registry_value(&format!(r"{app_entry}\shell\open"), "Icon", &icon_val);
        registry_value(&format!(r"{app_entry}\shell\open\command"), "", &format!("\"{executable_str}\" \"%1\""));
    }

    // App Paths
    for base in [r"HKLM\Software", r"HKCU\Software"] {
        let app_paths = format!(r"{base}\Microsoft\Windows\CurrentVersion\App Paths\mickey-rar.exe");
        registry_value(&app_paths, "", &executable_str);
        if let Some(parent) = std::path::Path::new(&executable).parent() {
            registry_value(&app_paths, "Path", &parent.display().to_string());
        }
    }

    trust_archive_file_types(&extensions);

    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::Shell::SHChangeNotify(
            windows_sys::Win32::UI::Shell::SHCNE_ASSOCCHANGED as i32,
            windows_sys::Win32::UI::Shell::SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}

fn register_uninstall(install_dir: &PathBuf, executable: &PathBuf, uninstaller: &PathBuf) {
    let key = r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\MickeyRAR";
    let values = [
        ("DisplayName", "Mickey RAR".to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", "Michael Maged".to_string()),
        ("InstallLocation", install_dir.display().to_string()),
        ("DisplayIcon", executable.display().to_string()),
        ("UninstallString", format!("\"{}\"", uninstaller.display())),
        ("QuietUninstallString", format!("\"{}\"", uninstaller.display())),
        ("WindowsInstaller", "0".to_string()),
        ("NoModify", "1".to_string()),
        ("NoRepair", "1".to_string()),
    ];
    for (name, value) in values { registry_value(key, name, &value); }
}

fn create_desktop_shortcut(executable: &PathBuf) {
    let target = executable.display().to_string().replace('\'', "''");
    let command = format!(
        "$desktop=[Environment]::GetFolderPath('Desktop'); $shell=New-Object -ComObject WScript.Shell; $link=$shell.CreateShortcut((Join-Path $desktop 'Mickey RAR.lnk')); $link.TargetPath='{}'; $link.WorkingDirectory='{}'; $link.IconLocation='{},0'; $link.Description='Mickey RAR archive manager'; $link.Save()",
        target,
        executable.parent().unwrap_or(executable).display().to_string().replace('\'', "''"),
        target
    );
    let mut powershell = Command::new("powershell.exe");
    powershell.creation_flags(CREATE_NO_WINDOW);
    let _ = powershell.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &command]).status();
}

fn notify_association_change() {
    unsafe {
        windows_sys::Win32::UI::Shell::SHChangeNotify(
            windows_sys::Win32::UI::Shell::SHCNE_ASSOCCHANGED as i32,
            windows_sys::Win32::UI::Shell::SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}

fn apply_archive_associations() {
    for ext in &ARCHIVE_EXTENSIONS {
        for base in [r"HKLM\Software\Classes", r"HKCU\Software\Classes"] {
            let ext_key = format!(r"{base}\{ext}");
            registry_value(&ext_key, "", "MickeyRAR.Archive");
            registry_value(&format!(r"{ext_key}\OpenWithProgids"), "MickeyRAR.Archive", "");
        }
    }
    notify_association_change();
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !is_elevated() {
        relaunch_as_admin()?;
        return Ok(());
    }
    let ui = InstallerWindow::new()?;
    center_window(&ui.window());
    let _ = ui.show();
    winicon::install();
    let step = Rc::new(std::cell::Cell::new(0u8));
    let ui_weak = ui.as_weak();
    let timer = Timer::default();
    let installed = Rc::new(std::cell::Cell::new(false));

    let program_files = env::var_os("ProgramW6432")
        .or_else(|| env::var_os("ProgramFiles"))
        .unwrap_or_else(|| "C:\\Program Files".into());
    let install_dir = PathBuf::from(program_files).join("Mickey RAR");
    let executable = install_dir.join("mickey-rar.exe");
    let seven_zip = install_dir.join("7z.exe");
    let seven_zip_dll = install_dir.join("7z.dll");
    let seven_zip_sfx = install_dir.join("7z.sfx");
    let uninstaller = install_dir.join("uninstall.exe");
    let icon_file = install_dir.join("icon.ico");

    timer.start(TimerMode::Repeated, Duration::from_millis(60), move || {
        if installed.get() { return; }
        let Some(ui) = ui_weak.upgrade() else { return; };

        match step.get() {
            0 => {
                ui.set_progress(0.10);
                // Close any running Mickey RAR instance so Windows releases file locks during upgrade
                let mut kill_cmd = Command::new("taskkill.exe");
                kill_cmd.creation_flags(CREATE_NO_WINDOW);
                let _ = kill_cmd.args(["/F", "/IM", "mickey-rar.exe"]).status();
                if fs::create_dir_all(&install_dir).is_err() {
                    std::process::exit(1);
                }
                step.set(1);
            }
            1 => {
                ui.set_progress(0.35);
                let mut wrote_exe = false;
                for _ in 0..15 {
                    if fs::write(&executable, PROGRAM_BYTES).is_ok() {
                        wrote_exe = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
                if !wrote_exe
                    || fs::write(&seven_zip, SEVEN_ZIP_BYTES).is_err()
                    || fs::write(&seven_zip_dll, SEVEN_ZIP_DLL_BYTES).is_err()
                    || fs::write(&seven_zip_sfx, SEVEN_ZIP_SFX_BYTES).is_err()
                    || fs::write(&uninstaller, UNINSTALLER_BYTES).is_err()
                    || fs::write(&icon_file, ICON_BYTES).is_err()
                {
                    std::process::exit(1);
                }
                step.set(2);
            }
            2 => {
                ui.set_progress(0.60);
                register_context_menu(&executable);
                step.set(3);
            }
            3 => {
                ui.set_progress(0.78);
                apply_archive_associations();
                step.set(4);
            }
            4 => {
                ui.set_progress(0.92);
                register_uninstall(&install_dir, &executable, &uninstaller);
                create_desktop_shortcut(&executable);
                notify_association_change();
                step.set(5);
            }
            _ => {
                ui.set_progress(1.0);
                installed.set(true);
                // Silent finish: launch Mickey RAR and close installer cleanly
                let _ = Command::new(&executable).spawn();
                std::thread::sleep(Duration::from_millis(250));
                std::process::exit(0);
            }
        }
    });

    ui.run()?;
    Ok(())
}
