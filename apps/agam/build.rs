fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/agam.ico");
    #[cfg(target_os = "windows")]
    embed_windows_icon();
}

#[cfg(target_os = "windows")]
fn embed_windows_icon() {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon_path = manifest_dir.join("../../assets/icons/agam.ico");
    if !icon_path.exists() {
        println!("cargo:warning=assets/icons/agam.ico not found; skipping PE icon embed");
        return;
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("agam_app.rc");
    let res_path = out_dir.join("agam_app.res");
    let escaped_icon = icon_path
        .canonicalize()
        .unwrap_or(icon_path)
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .trim_start_matches("\\\\?\\")
        .to_string();

    let ver = env!("CARGO_PKG_VERSION");
    let major = env!("CARGO_PKG_VERSION_MAJOR");
    let minor = env!("CARGO_PKG_VERSION_MINOR");
    let patch = env!("CARGO_PKG_VERSION_PATCH");
    let rc_contents = format!(
        "1 ICON \"{escaped_icon}\"\n\
1 VERSIONINFO\n\
FILEVERSION {major},{minor},{patch},0\n\
PRODUCTVERSION {major},{minor},{patch},0\n\
BEGIN\n\
  BLOCK \"StringFileInfo\"\n\
  BEGIN\n\
    BLOCK \"040904B0\"\n\
    BEGIN\n\
      VALUE \"FileDescription\", \"Agam — On-device dictation for Windows\"\n\
      VALUE \"ProductName\", \"Agam\"\n\
      VALUE \"OriginalFilename\", \"agam.exe\"\n\
      VALUE \"FileVersion\", \"{ver}\"\n\
      VALUE \"ProductVersion\", \"{ver}\"\n\
    END\n\
  END\n\
  BLOCK \"VarFileInfo\"\n\
  BEGIN\n\
    VALUE \"Translation\", 0x0409, 1200\n\
  END\n\
END\n"
    );

    if std::fs::write(&rc_path, rc_contents).is_err() {
        println!("cargo:warning=failed to write agam_app.rc; skipping PE icon embed");
        return;
    }

    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=Windows SDK rc.exe not found; skipping PE icon embed");
        return;
    };

    let status = Command::new(rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status();

    match status {
        Ok(s) if s.success() && Path::new(&res_path).exists() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        Ok(s) => {
            println!("cargo:warning=rc.exe exited with {s}; skipping PE icon embed");
        }
        Err(e) => {
            println!("cargo:warning=failed to launch rc.exe ({e}); skipping PE icon embed");
        }
    }
}

#[cfg(target_os = "windows")]
fn find_rc_exe() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    use std::process::Command;

    if let Ok(out) = Command::new("where.exe").arg("rc.exe").output()
        && out.status.success()
        && let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next()
    {
        let p = PathBuf::from(line.trim());
        if p.exists() {
            return Some(p);
        }
    }

    let kits_bin = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits_bin).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.join("x64").join("rc.exe").exists())
        .collect();
    versions.sort();
    versions.pop().map(|v| v.join("x64").join("rc.exe"))
}
