//! Tjek til tryk (preflight) as a hot folder: PDF.dk Desktop's own check, run on this computer in
//! the engine page (genbleed), with the profile the folder is set to. Each file is sorted by the
//! verdict into a subfolder named in Flow's language – Klar / Advarsler / Fejl (Ready / Warnings /
//! Errors) – and its reports go into Rapporter/ (Reports/): the PDF report Desktop makes (the
//! problems marked on the pages, for the operator or the customer) and, if chosen, the data report
//! (JSON) for an MIS. Klar/ holds only print files, so it can feed a RIP's own hot folder.
//!
//! With "fix and check again" the fixes Desktop's Ret valgte makes (bleed – generative, filled or
//! mirrored –, RGB → CMYK, boxes, hairlines, overprint, ink) are made first and the fixed file is
//! checked again: the fixed file is what is sorted, the original goes to Originals/.
//!
//! With "draft for the customer" the on-device language model (genbleed/ai, as in Desktop) writes a
//! draft e-mail from the findings – only the findings, never the document; one finding at a time,
//! numbers checked against it – as a text file in Rapporter/, marked as a draft for someone to read
//! before sending. The report's top gets the app's own sentences (can it be printed, what was fixed).
//!
//! A file dropped on the tool (not a hot folder) stays where it is; a fixed copy ("_rettet") and the
//! reports go next to it.
//!
//! The tool isn't in pdf.dk's catalogue (nothing goes to the server): `add_tool` puts it in.

use std::path::{Path, PathBuf};

use crate::config::{Bilingual, OptionChoice, ToolDefinition, ToolOption};

pub const TOOL_ID: &str = "preflight";

pub fn is_local(tool_id: &str) -> bool {
    tool_id == TOOL_ID
}

fn b(da: &str, en: &str) -> Bilingual {
    Bilingual { da: da.into(), en: en.into() }
}

/// Desktop's built-in profiles (printcheck.ts BUILTIN_IDS), with Desktop's names.
const PROFILES: &[(&str, &str, &str)] = &[
    ("offset", "Offset (bestrøget papir, FOGRA39)", "Offset (coated paper, FOGRA39)"),
    ("digital", "Digitaltryk", "Digital print"),
    ("large", "Storformat", "Large format"),
    ("office", "Kontor og digitaltryk (let)", "Office and digital print (light)"),
    ("gwgSheetCmyk", "GWG 2015 Arkoffset CMYK", "GWG 2015 Sheetfed Offset CMYK"),
    ("gwgSheetSpot", "GWG 2015 Arkoffset CMYK + spot", "GWG 2015 Sheetfed Offset CMYK + Spot"),
    ("gwgNews", "GWG 2015 Rulleoffset/avis", "GWG 2015 Web Offset/Newspaper"),
    ("gwgDigital", "GWG Digitaltryk", "GWG Digital Print"),
    ("x1a", "PDF/X-1a:2001", "PDF/X-1a:2001"),
    ("x3", "PDF/X-3:2002", "PDF/X-3:2002"),
    ("x4", "PDF/X-4", "PDF/X-4"),
];

/// Adds Tjek til tryk to the catalogue (live, cached or built in), once, after Add Bleed's group.
pub fn add_tool(tools: &mut Vec<ToolDefinition>) {
    if tools.iter().any(|t| t.id == TOOL_ID) {
        return;
    }
    let opt = |name: &str, kind: &str, label: Bilingual, default: serde_json::Value, choices: Vec<OptionChoice>| ToolOption {
        name: name.into(),
        kind: kind.into(),
        label: Some(label),
        default,
        choices,
        min: None,
        max: None,
        step: None,
        required: false,
        secret: false,
    };
    let profiles = PROFILES.iter().map(|(id, da, en)| OptionChoice { value: serde_json::Value::String((*id).into()), label: b(da, en) }).collect();
    let def = ToolDefinition {
        id: TOOL_ID.into(),
        endpoint: "local:preflight".into(),
        file_field: "file".into(),
        accepts: vec!["pdf".into()],
        output: "pdf".into(),
        category: "Tryk".into(),
        category_label: b("Tryk", "Print"),
        name: b("Tjek til tryk", "Preflight"),
        description: b(
            "Tjekker filen til tryk på computeren, retter det, der kan rettes, og sorterer den i Klar, Advarsler eller Fejl med en rapport",
            "Checks the file for print on this computer, fixes what can be fixed and sorts it into Ready, Warnings or Errors with a report",
        ),
        web_path: Bilingual::default(),
        options: vec![
            opt("profile", "select", b("Profil", "Profile"), "offset".into(), profiles),
            opt("text", "boolean", b("Tjek også tekst og stavning", "Also check text and spelling"), true.into(), vec![]),
            opt("report_pdf", "boolean", b("PDF-rapport", "PDF report"), true.into(), vec![]),
            opt("report_json", "boolean", b("Datarapport (JSON) til MIS", "Data report (JSON) for an MIS"), false.into(), vec![]),
            opt("fix", "boolean", b("Ret det, der kan rettes, og tjek igen", "Fix what can be fixed and check again"), false.into(), vec![]),
            opt(
                "fix_bleed",
                "select",
                b("Manglende bleed laves med", "Missing bleed is made with"),
                "gen".into(),
                vec![
                    OptionChoice { value: "gen".into(), label: b("Generativ (AI, på computeren)", "Generative (AI, on this computer)") },
                    OptionChoice { value: "fill".into(), label: b("Fyld fra motivet", "Fill from the picture") },
                    OptionChoice { value: "mirror".into(), label: b("Spejl kanten", "Mirror the edge") },
                ],
            ),
            opt("marks", "boolean", b("Tilføj skæremærker", "Add crop marks"), false.into(), vec![]),
            opt(
                "summary",
                "select",
                b("Udkast til mail til kunden (AI, på computeren)", "Draft e-mail for the customer (AI, on this computer)"),
                "".into(),
                [
                    ("", "Ingen", "None"),
                    ("auto", "På dokumentets sprog", "In the document's language"),
                    ("da", "Dansk", "Danish"),
                    ("en", "Engelsk", "English"),
                    ("de", "Tysk", "German"),
                    ("sv", "Svensk", "Swedish"),
                    ("nb", "Norsk", "Norwegian"),
                    ("fr", "Fransk", "French"),
                    ("es", "Spansk", "Spanish"),
                ]
                .iter()
                .map(|(v, da, en)| OptionChoice { value: (*v).into(), label: b(da, en) })
                .collect(),
            ),
        ],
    };
    // beside the other print tools
    let at = tools.iter().rposition(|t| t.category == "Tryk").map(|i| i + 1).unwrap_or(tools.len());
    tools.insert(at, def);
}

/// The verdict folders' names, in Flow's language.
pub fn verdict_dir(verdict: &str, english: bool) -> &'static str {
    match (verdict, english) {
        ("ok", false) => "Klar",
        ("ok", true) => "Ready",
        ("warn", false) => "Advarsler",
        ("warn", true) => "Warnings",
        (_, false) => "Fejl",
        (_, true) => "Errors",
    }
}

/// The reports' folder, in Flow's language.
pub fn reports_dir(english: bool) -> &'static str {
    if english { "Reports" } else { "Rapporter" }
}

/// A free name in `dir`: "Katalog.pdf", then "Katalog (2).pdf", …
fn free(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..1000).map(|n| dir.join(format!("{stem} ({n}).{ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// What a check did, for the job list and the notification.
pub struct Checked {
    /// The checked file where it now is (its reports beside it).
    pub output: PathBuf,
    /// "ok", "warn" or "error".
    pub verdict: String,
    /// One line: the verdict and the first problems.
    pub summary: String,
}

/// Checks `input`. `sort_in`: the folder whose verdict subfolders the file is moved into (a hot
/// folder); None: the file stays and the reports go next to it (a dropped file).
pub async fn run(input: &Path, options: &serde_json::Value, sort_in: Option<&Path>) -> Result<Checked, String> {
    let english = crate::genbleed::english();
    let s = |k: &str| options.get(k).and_then(|v| v.as_str()).map(String::from);
    let flag = |k: &str, d: bool| options.get(k).and_then(|v| v.as_bool().or_else(|| v.as_str().map(|s| s == "true" || s == "1"))).unwrap_or(d);
    let profile = s("profile").unwrap_or_else(|| "offset".into());
    let how = match s("fix_bleed").as_deref() {
        Some("fill") => "fill",
        Some("mirror") => "mirror",
        _ => "gen",
    };
    let summary = s("summary").unwrap_or_default();
    let job = crate::genbleed::CheckJob { profile: &profile, text: flag("text", true), pdf: flag("report_pdf", true), json: flag("report_json", false), fix: flag("fix", false), how, marks: flag("marks", false), summary: &summary };
    let done = crate::genbleed::preflight(input, &job, if english { "en" } else { "da" }).await?;
    let verdict = done.verdict.clone().unwrap_or_else(|| "error".into());
    let fixed = !done.bytes.is_empty();

    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("file").to_string();
    let ext = input.extension().and_then(|s| s.to_str()).unwrap_or("pdf").to_string();
    let w = |e: std::io::Error| e.to_string();
    let (file, reports) = match sort_in {
        // hot folder: the file (fixed, or as it came) into its verdict folder; reports in Rapporter/
        Some(base) => {
            let dir = base.join(verdict_dir(&verdict, english));
            tokio::fs::create_dir_all(&dir).await.map_err(w)?;
            let dest = free(&dir, &stem, &ext);
            if fixed {
                tokio::fs::write(&dest, &done.bytes).await.map_err(w)?;
                let orig = base.join("Originals");
                tokio::fs::create_dir_all(&orig).await.map_err(w)?;
                move_file(input, &free(&orig, &stem, &ext)).await.map_err(w)?;
            } else {
                move_file(input, &dest).await.map_err(w)?;
            }
            (dest, base.join(reports_dir(english)))
        }
        // dropped: the file stays; a fixed copy and the reports beside it
        None => {
            let dir = input.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
            let file = if fixed {
                let p = free(&dir, &format!("{stem}_{}", if english { "fixed" } else { "rettet" }), &ext);
                tokio::fs::write(&p, &done.bytes).await.map_err(w)?;
                p
            } else {
                input.to_path_buf()
            };
            (file, dir)
        }
    };
    let fstem = file.file_stem().and_then(|s| s.to_str()).unwrap_or(&stem).to_string();
    let report_stem = format!("{fstem} – {}", if english { "preflight" } else { "tjek til tryk" });
    if done.report.is_some() || done.json.is_some() || done.message.is_some() {
        tokio::fs::create_dir_all(&reports).await.map_err(w)?;
    }
    if let Some(pdf) = &done.report {
        tokio::fs::write(free(&reports, &report_stem, "pdf"), pdf).await.map_err(w)?;
    }
    if let Some(json) = &done.json {
        tokio::fs::write(free(&reports, &report_stem, "json"), json).await.map_err(w)?;
    }
    if let Some(msg) = &done.message {
        let name = format!("{fstem} – {}", if english { "draft for the customer" } else { "udkast til kunden" });
        tokio::fs::write(free(&reports, &name, "txt"), msg).await.map_err(w)?;
    }

    let head = match verdict.as_str() {
        "ok" => if english { format!("Ready for print · {}", done.profile) } else { format!("Klar til tryk · {}", done.profile) },
        "warn" => format!("{} · {}", warnings(done.warnings, english), done.profile),
        _ => {
            let e = done.errors;
            let errs = if english { format!("{e} error{}", if e == 1 { "" } else { "s" }) } else { format!("{e} fejl") };
            if done.warnings == 0 { format!("{errs} · {}", done.profile) } else { format!("{errs}, {} · {}", warnings(done.warnings, english), done.profile) }
        }
    };
    let head = if fixed { format!("{}: {} → {head}", if english { "Fixed" } else { "Rettet" }, done.fixed) } else { head };
    let first: Vec<&str> = done.notes.iter().take(3).map(|s| s.as_str()).collect();
    let summary = if first.is_empty() { head } else { format!("{head} – {}", first.join(" · ")) };
    Ok(Checked { output: file, verdict, summary })
}

fn warnings(n: u32, english: bool) -> String {
    match (english, n == 1) {
        (true, true) => "1 warning".into(),
        (true, false) => format!("{n} warnings"),
        (false, true) => "1 advarsel".into(),
        (false, false) => format!("{n} advarsler"),
    }
}

/// Rename, or copy and remove when the folders are on different disks.
async fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    match tokio::fs::rename(from, to).await {
        Ok(()) => Ok(()),
        Err(_) => {
            tokio::fs::copy(from, to).await?;
            tokio::fs::remove_file(from).await
        }
    }
}

/// Test runs: PDFDK_PREFLIGHT_TEST=<a folder> (with PDFDK_FLOW_CONFIG_DIR, so no watched folder of
/// the user's starts) checks every PDF in it as a hot folder would – sorted into the verdict
/// folders, reports in Rapporter/ – prints each verdict and quits. PDFDK_PREFLIGHT_PROFILE picks the
/// profile (default offset), PDFDK_PREFLIGHT_JSON=1 adds the data report.
pub fn start_test_hook(app: &tauri::AppHandle) {
    let Ok(dir) = std::env::var("PDFDK_PREFLIGHT_TEST") else { return };
    let profile = std::env::var("PDFDK_PREFLIGHT_PROFILE").unwrap_or_else(|_| "offset".into());
    let json = std::env::var("PDFDK_PREFLIGHT_JSON").is_ok();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let dir = PathBuf::from(dir);
        let mut options = serde_json::json!({ "profile": profile, "text": true, "report_pdf": true, "report_json": json });
        // PDFDK_PREFLIGHT_OPTS='{"text":false,"report_pdf":false}' – other option values
        if let Some(extra) = std::env::var("PDFDK_PREFLIGHT_OPTS").ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
            if let (Some(o), Some(e)) = (options.as_object_mut(), extra.as_object()) {
                for (k, v) in e {
                    o.insert(k.clone(), v.clone());
                }
            }
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("pdf")).unwrap_or(false)).collect()).unwrap_or_default();
        files.sort();
        let mut code = 0;
        for f in files {
            let t0 = std::time::Instant::now();
            match run(&f, &options, Some(&dir)).await {
                Ok(c) => println!("PREFLIGHT_TEST {} → {} ({:.1} s): {}", f.file_name().and_then(|n| n.to_str()).unwrap_or(""), c.output.display(), t0.elapsed().as_secs_f64(), c.summary),
                Err(e) => {
                    code = 1;
                    println!("PREFLIGHT_TEST {} failed: {e}", f.display());
                }
            }
        }
        handle.exit(code);
    });
}
