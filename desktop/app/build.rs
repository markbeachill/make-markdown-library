fn main() {
    let commands = &["api", "pick_folders", "pick_file", "open_place", "open_link", "start_with_windows"];
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(commands)),
    )
    .expect("the app could not be prepared");
}
