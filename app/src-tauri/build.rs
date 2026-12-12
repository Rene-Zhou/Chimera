include!("src/command_names.rs");

macro_rules! names {
    ($($name:ident),*) => { &[$(stringify!($name)),*] };
}

fn main() {
    check_debug_bundle();
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let bridge = "../bridge/dist/_chimera/bridge.js";
    println!("cargo:rerun-if-changed=../bridge/dist");
    println!("cargo:rerun-if-changed=placeholder-ui");
    let bytes = std::fs::read(bridge).unwrap_or_else(|error| {
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
        Vec::new()
    });
    std::fs::write(out_dir.join("bridge.js"), bytes).expect("copy bridge.js");

    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(app_commands!(names)));
    #[cfg(feature = "smoke")]
    let attributes = {
        println!("cargo:rerun-if-changed=capabilities/main.json");
        let mut main: serde_json::Value =
            serde_json::from_str(include_str!("capabilities/main.json")).unwrap();
        main["permissions"].as_array_mut().unwrap().extend(
            app_commands!(names)
                .iter()
                .filter(|name| name.starts_with("smoke_"))
                .map(|name| serde_json::Value::String(format!("allow-{}", name.replace('_', "-")))),
        );
        let capability = out_dir.join("main-smoke.json");
        std::fs::write(&capability, main.to_string()).expect("write smoke capability");
        attributes.capabilities_path_pattern(Box::leak(
            capability.to_string_lossy().into_owned().into_boxed_str(),
        ))
    };
    tauri_build::try_build(attributes).expect("Tauri build configuration");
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
