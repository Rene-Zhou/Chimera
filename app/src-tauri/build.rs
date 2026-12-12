include!("src/command_names.rs");

macro_rules! names {
    ($($name:ident),*) => { &[$(stringify!($name)),*] };
}

fn main() {
    check_debug_bundle();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(app_commands!(names))),
    )
    .expect("Tauri build configuration");
}

fn check_debug_bundle() {
    if std::env::var("PROFILE").as_deref() != Ok("debug") {
        return;
    }
    let Some(overrides) = std::env::var_os("TAURI_CONFIG") else {
        return;
    };
    let overrides: serde_json::Value =
        serde_json::from_str(overrides.to_str().expect("UTF-8 Tauri configuration"))
            .expect("JSON Tauri configuration");
    let identifier = overrides["identifier"].as_str();
    let file_associations = &overrides["bundle"]["fileAssociations"];
    assert!(
        identifier.is_none_or(|id| id == "io.github.rene.chimera.debug")
            && (file_associations.is_null()
                || file_associations.as_array().is_some_and(Vec::is_empty)),
        "Debug bundles must use io.github.rene.chimera.debug and have no file associations"
    );
}
