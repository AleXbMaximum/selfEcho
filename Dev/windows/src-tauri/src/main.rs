// No console window behind the app in a release build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `--export-bindings` writes src/bindings.ts and exits; `npm run bindings` runs it.
    if std::env::args().nth(1).as_deref() == Some("--export-bindings") {
        selfecho_windows::export_bindings().expect("could not write src/bindings.ts");
        return;
    }
    selfecho_windows::run();
}
