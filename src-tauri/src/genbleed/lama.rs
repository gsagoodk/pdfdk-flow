//! Copied from PDF.dk Desktop (src-tauri/src/lama.rs) – keep the two the same.
//!
//! Generativ bleed's model (LaMa) run natively with ONNX Runtime: CoreML on a Mac (graphics card
//! and Neural Engine), DirectML on Windows, the processor otherwise. In WKWebView a run on WebGPU
//! takes about a second, three times Chrome's, and a poster needs 28 of them.
//!
//! The runtime library isn't bundled: it is downloaded with the model (fillmodel.rs) and loaded
//! from the app's data folder. Where it is missing or fails, genfill.ts uses the web runtime.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ort::environment::Environment;
use ort::ep;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::TensorRef;

pub const SIZE: usize = 512;
const IMG: usize = 3 * SIZE * SIZE;
const MASK: usize = SIZE * SIZE;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider {
    CoreML,
    DirectML,
    Cpu,
}

impl Provider {
    /// What genfill.ts calls it (and the timing note in test builds shows).
    pub fn name(self) -> &'static str {
        match self {
            Provider::CoreML => "coreml",
            Provider::DirectML => "directml",
            Provider::Cpu => "cpu-native",
        }
    }
    /// The graphics card's provider here, if any.
    pub fn gpu() -> Option<Provider> {
        // Intel Macs: the processor (Apple's graphics layer refuses parts of the model there –
        // "MPSGraph doesn't support padded tensors on Intel macs")
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            Some(Provider::CoreML)
        } else if cfg!(windows) {
            Some(Provider::DirectML)
        } else {
            None
        }
    }
}

/// One process may have one ONNX Runtime environment, and the library is loaded once.
static ENV: OnceLock<Environment> = OnceLock::new();

/// Loads the runtime library (`preload` first: DLLs it needs, found by name once loaded).
/// `log` gets ONNX Runtime's messages (for the benchmark; the app passes none).
pub fn runtime(lib: &Path, preload: &[PathBuf], log: Option<ort::logging::LoggerFunction>) -> Result<&'static Environment, String> {
    if let Some(env) = ENV.get() {
        return Ok(env);
    }
    // Windows: DirectML.dll from our folder, not an older one in System32 (kept loaded for the
    // life of the app, as the runtime is)
    #[cfg(windows)]
    for p in preload {
        let l = unsafe { libloading::Library::new(p) }.map_err(|e| format!("{}: {e}", p.display()))?;
        std::mem::forget(l);
    }
    #[cfg(not(windows))]
    let _ = preload;
    let mut b = ort::init_from(lib).map_err(|e| e.to_string())?.with_name("pdfdk-lama").with_telemetry(false);
    if let Some(f) = log {
        b = b.with_logger(f);
    }
    let env = b.build().map_err(|e| e.to_string())?;
    Ok(ENV.get_or_init(|| env))
}

/// CoreML's knobs, for the benchmark to try; the app uses the defaults.
#[derive(Clone, Copy, Debug, Default)]
pub struct CoreMlOptions {
    /// fp16 sums on the graphics card
    pub low_precision: bool,
    /// CoreML's FastPrediction specialisation
    pub fast_prediction: bool,
    /// the graphics card and processor only, no Neural Engine
    pub gpu_only: bool,
}

pub struct Lama {
    session: Session,
    names: [String; 3],
    pub provider: Provider,
}

impl Lama {
    /// The model with this provider. `cache`: where CoreML keeps its compiled model, so it is
    /// compiled once. `verbose` logs where each layer runs (the benchmark).
    pub fn open(env: &Environment, model: &Path, provider: Provider, cache: Option<&Path>, verbose: bool) -> Result<Lama, String> {
        Self::open_with(env, model, provider, cache, verbose, CoreMlOptions::default())
    }

    /// The same with CoreML's knobs set.
    pub fn open_with(env: &Environment, model: &Path, provider: Provider, cache: Option<&Path>, verbose: bool, cm: CoreMlOptions) -> Result<Lama, String> {
        let e = |x: ort::Error| x.to_string();
        // One tile at a time: a fixed batch makes every shape static, so the shape arithmetic
        // folds away and CoreML can take whole stretches of the graph.
        let mut b = Session::builder(env)
            .map_err(e)?
            .with_dimension_override("batch", 1)
            .map_err(|x| x.to_string())?
            .with_optimization_level(GraphOptimizationLevel::All)
            .map_err(|x| x.to_string())?;
        if verbose {
            b = b.with_log_level(ort::logging::LogLevel::Verbose).map_err(|x| x.to_string())?;
        }
        match provider {
            Provider::CoreML => {
                let mut c = ep::CoreML::default()
                    .with_model_format(ep::coreml::ModelFormat::MLProgram)
                    // ALL: CoreML puts it on the graphics card (the Neural Engine alone was 6× slower)
                    .with_compute_units(if cm.gpu_only { ep::coreml::ComputeUnits::CPUAndGPU } else { ep::coreml::ComputeUnits::All })
                    .with_static_input_shapes(true);
                if cm.low_precision {
                    c = c.with_low_precision_accumulation_on_gpu(true);
                }
                if cm.fast_prediction {
                    c = c.with_specialization_strategy(ep::coreml::SpecializationStrategy::FastPrediction);
                }
                if let Some(d) = cache {
                    let _ = std::fs::create_dir_all(d);
                    c = c.with_model_cache_dir(d.to_string_lossy());
                }
                b = b.with_execution_providers([c.build().error_on_failure()]).map_err(|x| x.to_string())?;
            }
            Provider::DirectML => {
                // DirectML wants neither memory patterns nor parallel execution
                b = b
                    .with_memory_pattern(false)
                    .map_err(|x| x.to_string())?
                    .with_parallel_execution(false)
                    .map_err(|x| x.to_string())?
                    .with_execution_providers([ep::DirectML::default().build().error_on_failure()])
                    .map_err(|x| x.to_string())?;
            }
            // ort's default policy (most efficient device) would quietly pick CoreML again
            Provider::Cpu => b = b.with_auto_device(ort::session::builder::AutoDevicePolicy::PreferCPU).map_err(|x| x.to_string())?,
        }
        let session = b.commit_from_file(model).map_err(e)?;
        let ins: Vec<String> = session.inputs().iter().map(|i| i.name().to_string()).collect();
        let out = session.outputs().first().map(|o| o.name().to_string()).ok_or("no output")?;
        let (img, mask) = if ins.iter().any(|n| n == "image") && ins.iter().any(|n| n == "mask") {
            ("image".to_string(), "mask".to_string())
        } else if ins.len() == 2 {
            (ins[0].clone(), ins[1].clone())
        } else {
            return Err("unexpected model inputs".into());
        };
        Ok(Lama { session, names: [img, mask, out], provider })
    }

    /// The model's inputs and outputs (the benchmark prints them).
    #[allow(dead_code)]
    pub fn describe(&self) -> String {
        let s = &self.session;
        format!("{:?} -> {:?}", s.inputs().iter().map(|i| format!("{} {:?}", i.name(), i.dtype())).collect::<Vec<_>>(), s.outputs().iter().map(|o| format!("{} {:?}", o.name(), o.dtype())).collect::<Vec<_>>())
    }

    /// RGB 0–1 planar [1,3,512,512] and mask [1,1,512,512] (1 = fill) in; RGB 0–255 planar out.
    pub fn run(&mut self, img: &[f32], mask: &[f32]) -> Result<Vec<f32>, String> {
        if img.len() != IMG || mask.len() != MASK {
            return Err("wrong tile size".into());
        }
        let s = SIZE as i64;
        let ti = TensorRef::from_array_view(([1i64, 3, s, s], img)).map_err(|e| e.to_string())?;
        let tm = TensorRef::from_array_view(([1i64, 1, s, s], mask)).map_err(|e| e.to_string())?;
        let [ni, nm, no] = &self.names;
        let out = self.session.run(ort::inputs![ni.as_str() => ti, nm.as_str() => tm]).map_err(|e| e.to_string())?;
        let (_, data) = out[no.as_str()].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        if data.len() != IMG {
            return Err("unexpected output size".into());
        }
        Ok(data.to_vec())
    }
}

/// Opens and runs one empty tile, to be sure every layer runs (CoreML compiles on that first run).
pub fn open_checked(env: &Environment, model: &Path, p: Provider, cache: Option<&Path>) -> Result<Lama, String> {
    let mut l = Lama::open(env, model, p, cache, false)?;
    l.run(&vec![0.0; IMG], &vec![0.0; MASK])?;
    Ok(l)
}

// ── the app's side: one model, kept loaded, one run at a time ──

struct Loaded {
    lama: Lama,
    used: Instant,
}
static MODEL: Mutex<Option<Loaded>> = Mutex::new(None);
/// Freed after this long unused, as the web side does.
const IDLE: Duration = Duration::from_secs(15 * 60);

fn idle_watch() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(60));
            // try_lock: a run in progress isn't idle
            if let Ok(mut m) = MODEL.try_lock() {
                if m.as_ref().is_some_and(|l| l.used.elapsed() > IDLE) {
                    *m = None;
                }
            }
        });
    });
}

/// Loads the model natively (once) and says which provider runs it: "coreml", "directml" or, with
/// `cpu`, "cpu-native". Fails when the runtime library isn't downloaded or won't load (the window
/// then uses the web runtime). The processor alone is asked for only where the window has no
/// WebGPU: on an M3 Max it took 1.2 s a tile, WebGPU in WKWebView 1.05 s.
#[tauri::command]
pub async fn lama_start(app: tauri::AppHandle, cpu: bool) -> Result<String, String> {
    let (lib, preload, model, cache) = super::fillmodel::native_files(&app).ok_or("lama: no native runtime here")?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut m = MODEL.lock().map_err(|e| e.to_string())?;
        if let Some(l) = m.as_mut() {
            l.used = Instant::now();
            return Ok(l.lama.provider.name().to_string());
        }
        if !lib.is_file() && model.is_file() {
            // Intel Macs whose model came before 0.6.10: the runtime is fetched now, for next time
            super::fillmodel::fetch_extras(&app);
        }
        if !lib.is_file() || !model.is_file() {
            return Err(l!("Billedmodellen er ikke hentet.", "The image model has not been downloaded.").to_string());
        }
        if ENV.get().is_none() && !super::fillmodel::native_unchanged(&app) {
            return Err("lama: the runtime library doesn't match its checksum".into());
        }
        let env = runtime(&lib, &preload, None)?;
        // Intel Macs: no graphics card provider, so the processor at once – steadier than WebGPU on
        // their graphics, and the way older macOS (no WebGPU) must go anyway
        let intel_mac = cfg!(all(target_os = "macos", target_arch = "x86_64"));
        let p = if cpu || intel_mac { Provider::Cpu } else { Provider::gpu().ok_or("lama: no graphics card provider here")? };
        let lama = open_checked(env, &model, p, Some(&cache))?;
        let name = lama.provider.name().to_string();
        *m = Some(Loaded { lama, used: Instant::now() });
        idle_watch();
        Ok(name)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// One tile: the raw body is the picture (3 × 512 × 512 f32) then the mask (512 × 512 f32), both
/// little-endian; the answer is the picture drawn (3 × 512 × 512 f32), raw.
#[tauri::command]
pub async fn lama_run(request: tauri::ipc::Request<'_>) -> Result<tauri::ipc::Response, String> {
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("expected raw body".into());
    };
    if data.len() != (IMG + MASK) * 4 {
        return Err("wrong tile size".into());
    }
    let f: Vec<f32> = data.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    tauri::async_runtime::spawn_blocking(move || {
        let mut m = MODEL.lock().map_err(|e| e.to_string())?;
        let l = m.as_mut().ok_or("lama: not started")?;
        l.used = Instant::now();
        let out = l.lama.run(&f[..IMG], &f[IMG..])?;
        let mut bytes = Vec::with_capacity(out.len() * 4);
        for v in out {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Frees the model (the runtime library stays loaded; it can't be unloaded safely).
#[tauri::command]
pub async fn lama_stop() {
    let _ = tauri::async_runtime::spawn_blocking(|| {
        if let Ok(mut m) = MODEL.lock() {
            *m = None;
        }
    })
    .await;
}

/// The same without waiting: a run in progress keeps it (the model's files are being deleted).
pub fn free() {
    if let Ok(mut m) = MODEL.try_lock() {
        *m = None;
    }
}
