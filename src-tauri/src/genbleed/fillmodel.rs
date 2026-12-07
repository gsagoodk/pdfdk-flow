//! Generative bleed's image model in PDF.dk Flow – copied from PDF.dk Desktop (src-tauri/src/
//! fillmodel.rs; keep the file list, addresses and checksums the same as there): LaMa as ONNX,
//! ONNX Runtime's native library that runs it (lama.rs: CoreML on a Mac, DirectML on Windows) and
//! its WebAssembly for where the native one can't. None ships with Flow: downloaded once from
//! pdf.dk when the user says yes, checked against their SHA-256, then read offline ever after.
//!
//! When PDF.dk Desktop has already downloaded the same files (same names and sizes), Flow uses
//! Desktop's copy and downloads nothing; it never writes or deletes there. CoreML's compiled
//! copy is always Flow's own.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager};

/// (what the window calls it, file name, address, SHA-256, about how big).
type File = (&'static str, &'static str, &'static str, &'static str, u64);

/// lama_fp32.onnx rewritten by scripts/lama-coreml.py (the same maths in ops CoreML takes, so all
/// of it runs on the graphics card: 0.11 s a tile on an M3 Max, against 0.37 s for the original).
const MODEL: File = (
    "model",
    "lama_fp32_cm.onnx",
    "https://pdf.dk/ai/lama_fp32_cm.onnx",
    "20fa7d77054b93a14e006a85b24ff10b9c4c503f4831e32ce3857bd0082a5296",
    210_731_266,
);
/// Files earlier versions downloaded that nothing uses now: removed once the new ones are in place.
const OLD: &[&str] = &["lama_fp32.onnx"];

fn remove_old(d: &std::path::Path) {
    for name in OLD {
        for p in [d.join(name), d.join(format!("{name}.part"))] {
            let _ = std::fs::remove_file(p);
        }
    }
}
/// node_modules/onnxruntime-web/dist/ort-wasm-simd-threaded.asyncify.wasm of the version in
/// package.json (fillmodel.ts names the same version) – the build `onnxruntime-web/webgpu` loads,
/// with ONNX Runtime's own WebGPU support (the older JSEP build can't run LaMa's Fourier layers on
/// the graphics card). A new onnxruntime-web needs a new file. Kept where the native runtime is
/// too: it is the fallback when that won't load, and offline it couldn't be fetched then.
const WASM: File = (
    "wasm",
    "ort-1.31.1-asyncify.wasm",
    "https://pdf.dk/ai/ort-1.31.1-asyncify.wasm",
    "ca319e9539cd0f1e291cf56074760121eaf39650f5dbf84b6e52c07f4b2944ec",
    28_747_738,
);

/// The native runtime, Microsoft's release builds unchanged. Mac: libonnxruntime.dylib from the
/// NuGet package Microsoft.ML.OnnxRuntime 1.31.1 (runtimes/osx-arm64/native; with CoreML, signed
/// by Microsoft). Intel Macs: INTEL_ORT below.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const FILES: &[File] = &[
    MODEL,
    WASM,
    (
        "ort",
        "onnxruntime-1.31.1-osx-arm64.dylib",
        "https://pdf.dk/ai/onnxruntime-1.31.1-osx-arm64.dylib",
        "2685dc296147c47b0dbd8e0615547b12fc0c445d158d1f374cbd0705d9626fdc",
        44_830_288,
    ),
];
/// Windows: onnxruntime.dll from Microsoft.ML.OnnxRuntime.DirectML 1.24.4 (runtimes/win-x64/native;
/// the last DirectML build) and DirectML.dll from Microsoft.AI.DirectML 1.15.4 (bin/x64-win). That
/// one keeps its name (onnxruntime.dll asks for it by name), so its version is the folder.
#[cfg(all(windows, target_arch = "x86_64"))]
const FILES: &[File] = &[
    MODEL,
    WASM,
    (
        "dml",
        "directml-1.15.4/DirectML.dll",
        "https://pdf.dk/ai/directml-1.15.4/DirectML.dll",
        "9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1",
        18_527_776,
    ),
    (
        "ort",
        "onnxruntime-1.24.4-dml-win-x64.dll",
        "https://pdf.dk/ai/onnxruntime-1.24.4-dml-win-x64.dll",
        "e7eedec6a6f26dc39dc948276a75ef6d2bee3fff944d874ceed0bbd3b97bff40",
        17_328_152,
    ),
];
/// Intel Macs: libonnxruntime.1.23.2.dylib from Microsoft's release archive
/// onnxruntime-osx-x86_64-1.23.2.tgz (github.com/microsoft/onnxruntime, v1.23.2 – the last version
/// with an Intel Mac build; macOS 13.4 or later), fetched from Microsoft and unpacked here (ARCHIVE).
/// Run on the processor (lama.rs): some 10–20× WebAssembly on one core. Older macOS can't load it
/// and keeps the web runtime. An extra: without it the model is still "installed" (it was
/// downloaded before 0.6.10), and it is fetched in the background the first time it's missing.
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const INTEL_ORT: File = (
    "ort",
    "onnxruntime-1.23.2-osx-x86_64.dylib",
    "https://github.com/microsoft/onnxruntime/releases/download/v1.23.2/onnxruntime-osx-x86_64-1.23.2.tgz",
    "8c9c78de65ea3786f987c0d980e9c1b13a3a5fbc6b3e2965ba05b450e6e4c054",
    11_676_322,
);
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const FILES: &[File] = &[MODEL, WASM, INTEL_ORT];
#[cfg(not(any(target_os = "macos", all(windows, target_arch = "x86_64"))))]
const FILES: &[File] = &[MODEL, WASM];

/// A file fetched as an archive: (file name, the archive's SHA-256, the file's path in it).
const ARCHIVES: &[(&str, &str, &str)] = &[(
    "onnxruntime-1.23.2-osx-x86_64.dylib",
    "d10359e16347b57d9959f7e80a225a5b4a66ed7d7e007274a15cae86836485a6",
    "onnxruntime-osx-x86_64-1.23.2/lib/libonnxruntime.1.23.2.dylib",
)];

/// Files the model doesn't need to count as downloaded (Intel Macs' runtime); always in Flow's
/// own folder.
fn extra(f: &File) -> bool {
    ARCHIVES.iter().any(|a| a.0 == f.1)
}
fn required() -> impl Iterator<Item = &'static File> {
    FILES.iter().filter(|f| !extra(f))
}
/// Where a file is read from.
fn path_of(app: &AppHandle, f: &File) -> PathBuf {
    if extra(f) { own_dir(app) } else { dir(app) }.join(f.1)
}

/// For lama.rs: the runtime library, what must be loaded before it, the model, and CoreML's cache
/// folder. None where there is no native runtime.
pub fn native_files(app: &AppHandle) -> Option<(PathBuf, Vec<PathBuf>, PathBuf, PathBuf)> {
    let d = dir(app);
    let lib = FILES.iter().find(|f| f.0 == "ort")?;
    let preload = FILES.iter().filter(|f| f.0 == "dml").map(|f| d.join(f.1)).collect();
    Some((path_of(app, lib), preload, d.join(MODEL.1), own_dir(app).join("coreml-cache")))
}

/// The native libraries are still the ones checked at download: they are loaded into the app
/// (with library validation off on a Mac), so a changed file must not be.
pub fn native_unchanged(app: &AppHandle) -> bool {
    FILES.iter().filter(|f| f.0 == "ort" || f.0 == "dml").all(|f| sha256(&path_of(app, f)).is_ok_and(|s| s.eq_ignore_ascii_case(f.3)))
}

static DOWNLOADING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

/// Flow's own folder: where it downloads to, and CoreML's cache.
fn own_dir(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("pdfdk-flow")).join("ai")
}

/// PDF.dk Desktop's folder (its app data folder, identifier dk.pdf.client), when every file is
/// there in the size this list names – the same version. Read only.
fn desktop_dir() -> Option<PathBuf> {
    let d = dirs::data_dir()?.join("dk.pdf.client").join("ai");
    required().all(|f| std::fs::metadata(d.join(f.1)).is_ok_and(|m| m.is_file() && m.len() == f.4)).then_some(d)
}

/// Where the files are read from: Flow's own copy when complete, else Desktop's, else Flow's
/// (to download into).
fn dir(app: &AppHandle) -> PathBuf {
    let own = own_dir(app);
    if required().all(|f| own.join(f.1).is_file()) {
        return own;
    }
    desktop_dir().unwrap_or(own)
}

/// Whether the files are Desktop's copy (Indstillinger says so, and there is nothing to delete).
pub fn shared_with_desktop(app: &AppHandle) -> bool {
    let own = own_dir(app);
    !required().all(|f| own.join(f.1).is_file()) && desktop_dir().is_some()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// All files are there.
    installed: bool,
    /// Bytes on the computer (the files, and what a broken-off download left).
    bytes: u64,
    /// About how much a download is (all files).
    download_bytes: u64,
    downloading: bool,
    /// The files are PDF.dk Desktop's copy (nothing downloaded for Flow).
    shared: bool,
}

#[tauri::command]
pub fn fill_model_status(app: AppHandle) -> Status {
    let size = |p: PathBuf| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut bytes = 0;
    let mut installed = true;
    for f in FILES {
        let p = path_of(&app, f);
        installed &= extra(f) || p.is_file();
        bytes += size(p) + size(own_dir(&app).join(format!("{}.part", f.1)));
    }
    let shared = shared_with_desktop(&app);
    Status { installed, bytes: if shared { 0 } else { bytes }, download_bytes: FILES.iter().map(|f| f.4).sum(), downloading: DOWNLOADING.load(Ordering::Relaxed), shared }
}

/// Progress for the window: bytes so far and in all.
#[derive(serde::Serialize, Clone)]
pub struct Progress {
    done: u64,
    total: u64,
    /// "download", "check" while a checksum is computed, then "done".
    phase: &'static str,
}

/// Fetches what is missing (continuing a broken-off download), checks it and puts it in place.
#[tauri::command]
pub async fn fill_model_download(app: AppHandle, on_progress: Channel<Progress>) -> Result<(), String> {
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err(l!("Billedmodellen hentes allerede.", "The image model is already downloading.").into());
    }
    CANCEL.store(false, Ordering::SeqCst);
    let total: u64 = FILES.iter().map(|f| f.4).sum();
    let mut r = Ok(());
    let mut before = 0;
    for &(_, name, url, sum, bytes) in FILES {
        r = fetch(&app, name, url, sum, before, total, &on_progress).await;
        if r.is_err() {
            break;
        }
        before += bytes;
    }
    if r.is_ok() {
        remove_old(&own_dir(&app));
        let _ = on_progress.send(Progress { done: total, total, phase: "done" });
    }
    DOWNLOADING.store(false, Ordering::SeqCst);
    r
}

/// Stops a download (what was fetched is kept, to continue later).
#[tauri::command]
pub fn fill_model_cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

/// One of the files ("model" or "wasm"), as raw bytes.
#[tauri::command]
pub fn fill_model_read(app: AppHandle, which: String) -> Result<Response, String> {
    let name = FILES.iter().find(|f| f.0 == which).map(|f| f.1).ok_or("?")?;
    std::fs::read(dir(&app).join(name)).map(Response::new).map_err(|_| l!("Billedmodellen er ikke hentet.", "The image model has not been downloaded.").into())
}

/// Removes the files (any half download, and CoreML's compiled copy) to free the space.
#[tauri::command]
pub fn fill_model_delete(app: AppHandle) -> Result<(), String> {
    if DOWNLOADING.load(Ordering::Relaxed) {
        return Err(l!("Vent til hentningen er stoppet.", "Wait until the download has stopped.").into());
    }
    super::lama::free();
    // only Flow's own copy: Desktop's files are Desktop's
    let d = own_dir(&app);
    for &(kind, name, ..) in FILES {
        for p in [d.join(name), d.join(format!("{name}.part"))] {
            if p.exists() {
                match std::fs::remove_file(&p) {
                    // Windows can't delete a library still loaded; it goes next time
                    Err(_) if kind == "ort" || kind == "dml" => {}
                    r => r.map_err(|e| e.to_string())?,
                }
            }
        }
    }
    remove_old(&d);
    let _ = std::fs::remove_dir_all(d.join("coreml-cache"));
    Ok(())
}

async fn fetch(app: &AppHandle, name: &str, url: &str, want: &str, before: u64, total: u64, on_progress: &Channel<Progress>) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| lf!("Kunne ikke hente billedmodellen: {e}", "Couldn't download the image model: {e}");
    let d = own_dir(app);
    let target = d.join(name);
    if target.is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(target.parent().unwrap_or(&d)).map_err(|e| failed(&e))?;
    let part = d.join(format!("{name}.part"));
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);

    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(20))
        .user_agent(super::client_header())
        .build()
        .map_err(|e| failed(&e))?;
    let mut req = client.get(url);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let mut resp = req.send().await.map_err(|e| failed(&e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(failed(&status));
    }
    // 206: the server continues where we stopped; 200: it sends the whole file, so start over.
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT && have > 0;
    let mut done = if resumed { have } else { 0 };
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(&part)
        .map_err(|e| failed(&e))?;
    let mut last = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| failed(&e))? {
        if CANCEL.load(Ordering::SeqCst) {
            return Err("fill:cancelled".into());
        }
        file.write_all(&chunk).map_err(|e| failed(&e))?;
        done += chunk.len() as u64;
        if done - last >= 1 << 20 {
            last = done;
            let _ = on_progress.send(Progress { done: before + done, total, phase: "download" });
        }
    }
    file.flush().map_err(|e| failed(&e))?;
    drop(file);

    // The whole file is checked, also the part fetched before a break.
    let _ = on_progress.send(Progress { done: before + done, total, phase: "check" });
    let p2 = part.clone();
    let sum = tauri::async_runtime::spawn_blocking(move || sha256(&p2)).await.map_err(|e| failed(&e))?.map_err(|e| failed(&e))?;
    // an archive: its own checksum, then the one file taken out of it, checked as well
    if let Some(&(_, archive_sum, member)) = ARCHIVES.iter().find(|a| a.0 == name) {
        let ok = sum.eq_ignore_ascii_case(archive_sum);
        let (p2, out) = (part.clone(), d.join(format!("{name}.unpacked")));
        let out2 = out.clone();
        let unpacked = if ok { tauri::async_runtime::spawn_blocking(move || unpack(&p2, member, &out2)).await.map_err(|e| failed(&e))? } else { Ok(()) };
        let _ = std::fs::remove_file(&part);
        if let Err(e) = unpacked {
            let _ = std::fs::remove_file(&out);
            return Err(failed(&e));
        }
        let good = ok && sha256(&out).is_ok_and(|s| s.eq_ignore_ascii_case(want));
        if !good {
            let _ = std::fs::remove_file(&out);
            return Err(l!(
                "Den hentede billedmodel var ikke den rigtige (kontrolsummen passer ikke) og er slettet. Prøv igen.",
                "The downloaded image model wasn't the right one (the checksum doesn't match) and was deleted. Try again."
            )
            .into());
        }
        return std::fs::rename(&out, &target).map_err(|e| failed(&e));
    }
    if !sum.eq_ignore_ascii_case(want) {
        let _ = std::fs::remove_file(&part);
        return Err(l!(
            "Den hentede billedmodel var ikke den rigtige (kontrolsummen passer ikke) og er slettet. Prøv igen.",
            "The downloaded image model wasn't the right one (the checksum doesn't match) and was deleted. Try again."
        )
        .into());
    }
    std::fs::rename(&part, &target).map_err(|e| failed(&e))?;
    Ok(())
}

/// One file out of a .tgz.
fn unpack(archive: &std::path::Path, member: &str, out: &std::path::Path) -> std::io::Result<()> {
    let mut t = tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(archive)?));
    for e in t.entries()? {
        let mut e = e?;
        // Microsoft's archives name their files "./onnxruntime-…"
        let path = e.path()?.components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect::<PathBuf>();
        if path == std::path::Path::new(member) {
            let mut f = std::fs::File::create(out)?;
            std::io::copy(&mut e, &mut f)?;
            return f.flush();
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::NotFound, member.to_string()))
}

/// Intel Macs: the runtime fetched in the background when the model is there but it isn't (models
/// downloaded before 0.6.10) – the next generative bleed runs natively. Quietly nothing on failure.
pub fn fetch_extras(app: &AppHandle) {
    let missing: Vec<&'static File> = FILES.iter().filter(|f| extra(f) && !own_dir(app).join(f.1).is_file()).collect();
    if missing.is_empty() || !required().all(|f| dir(app).join(f.1).is_file()) || DOWNLOADING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let quiet: Channel<Progress> = Channel::new(|_| Ok(()));
        for f in missing {
            match fetch(&app, f.1, f.2, f.3, 0, f.4, &quiet).await {
                Ok(()) => crate::add_log(&format!("Generative bleed: {} downloaded (the model runs natively from now on)", f.1)),
                Err(e) => crate::add_log(&format!("Generative bleed: {} not downloaded: {e}", f.1)),
            }
        }
        DOWNLOADING.store(false, Ordering::SeqCst);
    });
}

fn sha256(p: &std::path::Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(ctx.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}
