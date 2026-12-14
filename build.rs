//! Puts the icon, the manifest and the version info (assets/app.rc) into the program, using the resource
//! tools from the Windows SDK and Visual Studio Build Tools. Without them it still builds, just plainer.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    compile_resources("assets/app.rc");
}

fn compile_resources(rc_file: &str) {
    let res_dir = Path::new(rc_file).parent().unwrap();
    println!("cargo:rerun-if-changed={}", res_dir.display());
    let (Some(rc), Some(cvtres)) = (find_rc(), find_cvtres()) else {
        println!("cargo:warning=rc.exe or cvtres.exe not found: building without icon and manifest");
        return;
    };
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (res, obj) = (out.join("resources.res"), out.join("resources.o"));
    // rc.exe lives in ...\Windows Kits\10\bin\<version>\x64; its headers in ...\Windows Kits\10\Include\<version>.
    let version_dir = rc.parent().and_then(Path::parent).unwrap();
    let kits = version_dir.parent().and_then(Path::parent).unwrap();
    let include = kits.join("Include").join(version_dir.file_name().unwrap());
    run(Command::new(&rc).args(["/nologo", "/I"]).arg(include.join("um")).arg("/I").arg(include.join("shared")).arg("/fo").arg(&res).arg(rc_file));
    run(Command::new(&cvtres).args(["/nologo", "/machine:x64"]).arg(format!("/out:{}", obj.display())).arg(&res));
    println!("cargo:rustc-link-arg-bins={}", obj.display());
}

fn run(cmd: &mut Command) {
    let status = cmd.status().expect("could not start a resource tool");
    assert!(status.success(), "{cmd:?} failed");
}

/// The newest x64 rc.exe in the Windows SDK.
fn find_rc() -> Option<PathBuf> {
    newest(Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin"), &["x64", "rc.exe"])
}

/// The newest cvtres.exe in Visual Studio (Build Tools or a full edition).
fn find_cvtres() -> Option<PathBuf> {
    for root in [r"C:\Program Files\Microsoft Visual Studio", r"C:\Program Files (x86)\Microsoft Visual Studio"] {
        for year in subdirs(Path::new(root)).into_iter().rev() {
            for edition in subdirs(&year) {
                let found = newest(&edition.join(r"VC\Tools\MSVC"), &["bin", "Hostx64", "x64", "cvtres.exe"]);
                if found.is_some() {
                    return found;
                }
            }
        }
    }
    None
}

fn newest(dir: &Path, below: &[&str]) -> Option<PathBuf> {
    subdirs(dir).into_iter().rev().map(|d| below.iter().fold(d, |p, part| p.join(part))).find(|p| p.exists())
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    dirs.sort();
    dirs
}
