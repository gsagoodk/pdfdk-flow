// Tjek til tryk's AI summary: the on-device language model, as in PDF.dk Desktop (its build.rs –
// keep the two alike): Apple's model through a Swift bridge, llama.cpp's Vulkan DLL loaded late.
fn main() {
    apple_ai::build();
    vulkan_delay_load();
    tauri_build::build()
}

/// Windows with the `vulkan` feature: vulkan-1.dll (a graphics driver's Vulkan loader) loaded the
/// first time it is used – the open model's start – not when the app starts, so the app still opens
/// on a PC without it (some virtual machines and servers); src/genbleed/ai/mod.rs then says the model can't run.
fn vulkan_delay_load() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && std::env::var_os("CARGO_FEATURE_VULKAN").is_some() {
        println!("cargo:rustc-link-arg=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
}

/// The bridge to Apple's on-device language model (src/genbleed/ai/apple_bridge.swift), on macOS only:
/// compiled with `swiftc` into a static library and linked in. Where that can't be done (no Swift
/// compiler, or another system) the app is built without it and says Apple's model isn't there.
mod apple_ai {
    use std::{env, path::PathBuf, process::Command};

    pub fn build() {
        println!("cargo:rustc-check-cfg=cfg(pdfdk_apple_ai)");
        println!("cargo:rerun-if-changed=src/genbleed/ai/apple_bridge.swift");
        println!("cargo:rerun-if-env-changed=PDFDK_NO_APPLE_AI");
        if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") || env::var_os("PDFDK_NO_APPLE_AI").is_some() {
            return;
        }
        if let Err(e) = compile() {
            println!("cargo:warning=Apple's on-device model left out of this build: {e}");
        }
    }

    fn compile() -> Result<(), String> {
        let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "arm64",
            Ok("x86_64") => "x86_64",
            other => return Err(format!("unknown architecture {other:?}")),
        };
        // The same oldest macOS as the rest of the app (tauri.conf.json minimumSystemVersion).
        let min = env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "11.0".into());
        let target = format!("{arch}-apple-macos{min}");
        let out = PathBuf::from(env::var("OUT_DIR").unwrap());
        let lib = out.join("libpdfdk_apple_ai.a");
        let sdk = xcrun(&["--sdk", "macosx", "--show-sdk-path"])?;

        let status = Command::new("xcrun")
            .args(["--sdk", "macosx", "swiftc", "-emit-library", "-static", "-parse-as-library", "-swift-version", "5", "-O"])
            .args(["-module-name", "PdfdkAppleAi", "-target", &target, "-sdk", &sdk])
            .arg("src/genbleed/ai/apple_bridge.swift")
            .arg("-o")
            .arg(&lib)
            .status()
            .map_err(|e| format!("swiftc: {e}"))?;
        if !status.success() {
            return Err("swiftc failed".into());
        }

        // Where the Swift runtime and its compatibility libraries are, for the linker.
        let info = Command::new("xcrun")
            .args(["--sdk", "macosx", "swiftc", "-print-target-info", "-target", &target])
            .output()
            .map_err(|e| format!("swiftc -print-target-info: {e}"))?;
        let info: serde_json::Value = serde_json::from_slice(&info.stdout).map_err(|e| format!("target info: {e}"))?;
        if let Some(paths) = info["paths"]["runtimeLibraryPaths"].as_array() {
            for p in paths.iter().filter_map(|p| p.as_str()) {
                println!("cargo:rustc-link-search=native={p}");
            }
        }
        println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib=static=pdfdk_apple_ai");
        // Weak: on macOS before 26 the framework isn't there, and the app must still start.
        let has_fm = PathBuf::from(&sdk).join("System/Library/Frameworks/FoundationModels.framework").exists();
        if has_fm {
            println!("cargo:rustc-link-arg=-Wl,-weak_framework,FoundationModels");
        }
        // Swift's concurrency library first came with macOS 12; on 11 it is simply not used.
        println!("cargo:rustc-link-arg=-Wl,-weak-lswift_Concurrency");
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
        println!("cargo:rustc-cfg=pdfdk_apple_ai");
        Ok(())
    }

    fn xcrun(args: &[&str]) -> Result<String, String> {
        let o = Command::new("xcrun").args(args).output().map_err(|e| format!("xcrun: {e}"))?;
        if !o.status.success() {
            return Err(format!("xcrun {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    }
}
