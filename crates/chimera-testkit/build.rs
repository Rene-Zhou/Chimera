use std::path::Path;

fn main() {
    let source = Path::new("../../Sources/CChmlib");
    for file in ["chm_lib.c", "lzx.c", "lzx.h", "include/chm_lib.h"] {
        println!("cargo:rerun-if-changed={}", source.join(file).display());
    }

    let mut build = cc::Build::new();
    build
        .include(source.join("include"))
        .file(source.join("chm_lib.c"))
        .file(source.join("lzx.c"))
        .warnings(false);

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Vendored chmlib 的 PPC_BSTR 分支把宽字符路径直接传给 CreateFileW。
        build
            .define("WIN32", None)
            .define("PPC_BSTR", None)
            .define("UNICODE", None);
    }

    build.compile("chimera_testkit_chmlib");
}
