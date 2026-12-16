fn main() {
    // Tauri embeds the executable icon in a Windows resource that Cargo can otherwise reuse.
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build()
}
