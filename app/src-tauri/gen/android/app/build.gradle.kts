import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

val distribution = providers.gradleProperty("chimeraDistribution").orNull == "true"
val safSmoke = providers.gradleProperty("chimeraSafSmoke").orNull == "true"
val compositionSmoke = providers.gradleProperty("chimeraCompositionSmoke").orNull == "true"
val readerSmoke = providers.gradleProperty("chimeraReaderSmoke").orNull == "true"
val readerChmSmoke = providers.gradleProperty("chimeraReaderChmSmoke").orNull == "true"
val runtimeSmoke = providers.gradleProperty("chimeraReaderRuntimeSmoke").orNull == "true"
require(!runtimeSmoke || !(readerSmoke || readerChmSmoke || safSmoke || compositionSmoke || distribution)) {
    "chimeraReaderRuntimeSmoke requires a dedicated debug build"
}
require(!readerChmSmoke || (!readerSmoke && !safSmoke && !compositionSmoke && !distribution)) {
    "chimeraReaderChmSmoke requires a dedicated debug build"
}
require(!readerSmoke || (!safSmoke && !compositionSmoke && !distribution)) {
    "chimeraReaderSmoke cannot be combined with chimeraSafSmoke, chimeraCompositionSmoke or chimeraDistribution"
}
require(!compositionSmoke || (!safSmoke && !distribution)) {
    "chimeraCompositionSmoke cannot be combined with chimeraSafSmoke or chimeraDistribution"
}

android {
    compileSdk = 37
    namespace = "io.github.rene.chimera.debug"
    defaultConfig {
        applicationId = "io.github.rene.chimera.debug"
        buildConfigField("boolean", "ACCEPT_VIEW", "false")
        minSdk = 29
        targetSdk = 37
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
    }
    if (distribution) {
        sourceSets["release"].manifest.srcFile("src/distribution/AndroidManifest.xml")
    }
    val readerSources = file("../../../mobile-reader-android")
    val probe = file("../../../../../tools/mobile-android/reader")
    if (!readerSmoke && !readerChmSmoke) {
        val runtimeAssets = tasks.register<Sync>("copyReaderRuntimeAssets") {
            from("../../../../mobile-reader/www") {
                include("index.android.html", "reader.js", "reader.css")
            }
            into(layout.buildDirectory.dir("readerRuntimeAssets/reader"))
        }
        sourceSets["main"].apply {
            java.srcDir(readerSources)
            assets.srcDir(layout.buildDirectory.dir("readerRuntimeAssets").get().asFile)
        }
        if (!runtimeSmoke) {
            sourceSets["main"].java.srcDir("../../../reading-flow-android")
            sourceSets["testDebug"].java.srcDir(probe.resolve("ordinaryTest"))
        }
        tasks.named("preBuild").configure { dependsOn(runtimeAssets) }
    }
    if (runtimeSmoke) {
        sourceSets["debug"].apply {
            java.srcDir(probe.resolve("runtime"))
            manifest.srcFile(probe.resolve("runtime/AndroidManifest.xml"))
        }
        sourceSets["testDebug"].java.srcDir(probe.resolve("runtimeTest"))
        buildTypes.getByName("debug").applicationIdSuffix = ".readerport"
        tasks.matching { it.name.startsWith("pre") && it.name.endsWith("ReleaseBuild") }.configureEach {
            doFirst { throw GradleException("chimeraReaderRuntimeSmoke is debug only") }
        }
    }
    if (readerSmoke || readerChmSmoke) {
        // 旧验收宿主仅复用布局，父页与样本在同一个任务中打包。
        sourceSets["debug"].java.srcDir(readerSources.resolve("composition"))
        val readerAssets = tasks.register<Sync>("copyReaderSmokeAssets") {
            from("../../../../mobile-reader/www") {
                include("index.android.html", "reader.js", "reader.css")
            }
            val bridge = file("../../../../bridge/dist/_chimera/bridge.js")
            inputs.file(bridge)
            if (readerChmSmoke) {
                // 只复制固定 A 层工程产物。bridge 由 Rust 在编译期嵌入。
                val css = file("../../../../../tools/mobile-reader-host/fixtures/reader-css/reader-css.chm")
                val anchors = file("../../../../../fixtures/chm-built/chmcmd/anchors.chm")
                inputs.files(css, anchors)
                from(css, anchors)
            } else {
                from(bridge)
                from(probe.resolve("sample"))
            }
            into(layout.buildDirectory.dir("readerSmokeAssets/reader"))
        }
        sourceSets["debug"].apply {
            java.srcDir(probe.resolve("java"))
            java.srcDir(probe.resolve(if (readerChmSmoke) "chm" else "synthetic"))
            manifest.srcFile(probe.resolve("AndroidManifest.xml"))
            assets.srcDir(layout.buildDirectory.dir("readerSmokeAssets").get().asFile)
        }
        sourceSets["testDebug"].java.apply {
            srcDir(probe.resolve("sharedTest"))
            srcDir(probe.resolve(if (readerChmSmoke) "chmTest" else "test"))
        }
        // ARM64 和 universal 等变体各有独立的 pre…DebugBuild，共用 preBuild。
        tasks.named("preBuild").configure { dependsOn(readerAssets) }
        buildTypes.getByName("debug").applicationIdSuffix = if (readerChmSmoke) ".readerchm" else ".reader"
        if (readerChmSmoke) {
            // Tauri 插件在配置阶段同时查找两种变体的 JNI 任务，须保留任务定义。
            tasks.matching { it.name.startsWith("pre") && it.name.endsWith("ReleaseBuild") }.configureEach {
                doFirst { throw GradleException("chimeraReaderChmSmoke is debug only") }
            }
        }
    }
    if (compositionSmoke) {
        sourceSets["debug"].apply {
            java.srcDir("../../../../../tools/mobile-android/composition/java")
            manifest.srcFile("../../../../../tools/mobile-android/composition/AndroidManifest.xml")
        }
        buildTypes.getByName("debug").applicationIdSuffix = ".composition"
    }
    if (safSmoke) {
        sourceSets["testDebug"].java.srcDir("../../../../../tools/mobile-android/smoke/test")
        val fixture = tasks.register<Sync>("copySmokeFixture") {
            from("../../../../../fixtures/chm-built/chmcmd/basic-utf8.chm")
            into(layout.buildDirectory.dir("smokeAssets"))
        }
        sourceSets["debug"].apply {
            java.srcDir("../../../../../tools/mobile-android/smoke/java")
            manifest.srcFile("../../../../../tools/mobile-android/smoke/AndroidManifest.xml")
            assets.srcDir(layout.buildDirectory.dir("smokeAssets").get().asFile)
            tasks.matching { it.name == "preDebugBuild" || it.name == "preBuild" }.configureEach { dependsOn(fixture) }
        }
    }
    sourceSets["test"].apply {
        java.srcDir("../../../../../tools/mobile-android/test")
    }
    testOptions.unitTests.isIncludeAndroidResources = true
    buildTypes {
        getByName("debug") {
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {
                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            if (distribution) {
                buildConfigField("boolean", "ACCEPT_VIEW", "true")
            }
            optimization {
               enable = true
            }
            proguardFiles(
                *fileTree(".") {
                  include("**/*.pro")
                  exclude("build/**")
                }.files.toTypedArray()
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    buildFeatures {
        buildConfig = true
    }
}

androidComponents {
    if (distribution) {
        onVariants(selector().withBuildType("release")) {
            it.applicationId.set("io.github.rene.chimera")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.16.1")
}

apply(from = file("tauri.build.gradle.kts"))

tasks.withType<Test>().configureEach {
    val sample = file("../../../../../fixtures/chm-built/chmcmd/basic-utf8.chm")
    inputs.file(sample)
    systemProperty("chimera.fixture", sample.absolutePath)
}
