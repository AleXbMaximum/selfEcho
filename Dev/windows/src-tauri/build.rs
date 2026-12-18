use std::{env, fs, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        native_window();
    }
    tauri_build::build()
}

// tauri-build copies the same companion beside the host for development and into NSIS.
fn native_window() {
    println!("cargo:rerun-if-changed=../native");
    let target = env::var("TARGET").unwrap();
    let compiler = env::var_os("WINDIR").expect("Build the native Windows shell on Windows.");
    let framework = Path::new(&compiler).join(r"Microsoft.NET\Framework64\v4.0.30319");
    fs::create_dir_all("target/native").expect("create the native window output directory");
    let mut command = Command::new(framework.join("csc.exe"));
    command.args([
        "/nologo",
        "/warnaserror+",
        "/optimize+",
        "/target:winexe",
        "/codepage:65001",
        "/win32icon:icons/icon.ico",
        "/win32manifest:../native/app.manifest",
        "/resource:../native/Glass.xaml,Glass.xaml",
        "/reference:System.Web.Extensions.dll",
        "/reference:System.Xaml.dll",
        "/reference:System.Xml.Linq.dll",
    ]);
    for library in ["WindowsBase", "PresentationCore", "PresentationFramework"] {
        command.arg(format!("/reference:{}/WPF/{library}.dll", framework.display()));
    }
    command.arg(format!("/out:target/native/selfEcho.Window-{target}.exe"));
    for file in fs::read_dir("../native").expect("read native sources") {
        let path = file.expect("read native source").path();
        if path.extension().is_some_and(|extension| extension == "cs") {
            command.arg(path);
        }
    }
    let status = command.status().expect("run the Windows .NET Framework C# compiler");
    assert!(status.success(), "The native Windows window did not compile.");
}
