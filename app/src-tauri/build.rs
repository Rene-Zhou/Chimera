include!("src/command_names.rs");

macro_rules! names {
    ($($name:ident),*) => { &[$(stringify!($name)),*] };
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(chimera_ios_port_probe)");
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
    select_frontend(&out_dir);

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

/// 选择嵌入的主界面资源（WP2.4）。
///
/// - `smoke` feature：仍用 `placeholder-ui/`（冒烟页面依赖它的 DOM 与 shell.js）。
/// - 其他构建用 `tauri.conf.json` 的 `frontendDist`（`../ui/dist`）。调试构建在前端尚未构建时
///   （例如 CI 中只跑 `cargo test` 的 Rust 任务）改用 OUT_DIR 中的说明页，正式构建则直接失败。
///
/// 覆盖项与 Tauri CLI 传入的 `TAURI_CONFIG` 合并后经 `rustc-env` 交给 `generate_context!`。
fn select_frontend(out_dir: &std::path::Path) {
    println!("cargo:rerun-if-env-changed=TAURI_CONFIG");
    println!("cargo:rerun-if-changed=../ui/dist");
    let dist = if cfg!(feature = "smoke") {
        Some("placeholder-ui".to_owned())
    } else if std::path::Path::new("../ui/dist/index.html").is_file() {
        None
    } else {
        assert_ne!(
            std::env::var("PROFILE").as_deref(),
            Ok("release"),
            "app/ui/dist is missing: run `pnpm --filter @chimera/ui build` first"
        );
        println!(
            "cargo:warning=app/ui/dist is missing; embedding a stub page. Run `pnpm --filter @chimera/ui build`."
        );
        let stub = out_dir.join("ui-stub");
        std::fs::create_dir_all(&stub).expect("create stub frontend");
        std::fs::write(
            stub.join("index.html"),
            "<!doctype html><meta charset=\"utf-8\"><title>Chimera</title>\
             <p>前端尚未构建：在仓库根目录运行 <code>pnpm --filter @chimera/ui build</code>。</p>",
        )
        .expect("write stub frontend");
        Some(stub.to_string_lossy().into_owned())
    };
    let Some(dist) = dist else {
        return;
    };
    let mut config: serde_json::Value = std::env::var("TAURI_CONFIG")
        .ok()
        .map(|value| serde_json::from_str(&value).expect("JSON Tauri configuration"))
        .unwrap_or_else(|| serde_json::json!({}));
    if !config["build"].is_object() {
        config["build"] = serde_json::json!({});
    }
    config["build"]["frontendDist"] = serde_json::Value::String(dist);
    println!("cargo:rustc-env=TAURI_CONFIG={config}");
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
