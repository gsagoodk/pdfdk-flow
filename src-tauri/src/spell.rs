//! Tjek til tryk › Tekst og sprog's spelling (copied from PDF.dk Desktop's spell.rs – keep the two alike): the computer's own spell checker – macOS's (NSSpellChecker, the one
//! TextEdit and Mail use) and Windows' (ISpellChecker, Windows 8 and later) – with the dictionaries
//! the user has installed and words they have taught it. Nothing is downloaded or sent anywhere.
//! The window sends the words (textcheck.ts has already left out names, numbers and the like);
//! the answer says which are unknown and what the checker suggests.

#[derive(serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SpellResult {
    /// The dictionary used ("da", "en_GB" …); None: no dictionary for the language here.
    pub lang: Option<String>,
    /// Indexes of unknown words, with up to three suggestions each.
    pub bad: Vec<(usize, Vec<String>)>,
}

/// `lang`: "da", "en", "de", "sv", "nb", "fr", "es" (two letters, as textcheck.ts detects it).
#[tauri::command]
pub async fn spell_check(app: tauri::AppHandle, lang: String, words: Vec<String>) -> Result<SpellResult, String> {
    imp::check(app, lang, words).await
}

/// The languages the computer can check (two letters).
#[tauri::command]
pub async fn spell_languages(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    imp::languages(app).await
}

#[cfg(target_os = "macos")]
mod imp {
    use super::SpellResult;
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSRange, NSString};

    /// AppKit's checker is used from the main thread only.
    async fn on_main<T: Send + 'static>(app: &tauri::AppHandle, f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(f());
        })
        .map_err(|e| e.to_string())?;
        tauri::async_runtime::spawn_blocking(move || rx.recv().map_err(|e| e.to_string())).await.map_err(|e| e.to_string())?
    }

    fn available() -> Vec<String> {
        NSSpellChecker::sharedSpellChecker().availableLanguages().iter().map(|s| s.to_string()).collect()
    }

    /// The checker's dictionaries for a language: all regional ones ("en_GB", "en_US" …), the
    /// user's preferred first – a word counts as wrong only if none of them knows it, so a
    /// document in American English isn't marked by a British dictionary, or the other way round.
    fn dictionaries(lang: &str) -> Vec<String> {
        let sc = NSSpellChecker::sharedSpellChecker();
        let all: Vec<String> = sc.availableLanguages().iter().map(|s| s.to_string()).collect();
        let pref: Vec<String> = sc.userPreferredLanguages().iter().map(|s| s.to_string()).collect();
        let fits = |s: &String| s == lang || s.starts_with(&format!("{lang}_")) || s.starts_with(&format!("{lang}-")) || (lang == "nb" && (s == "no" || s.starts_with("nb") || s.starts_with("no_")));
        // the user's own first; then the regional variants named outright – inside the app "en"
        // means the user's English (British, say), so American and British spellings both pass;
        // then any other the computer has. Four at most: each word is looked up in each.
        let regional: &[&str] = match lang {
            "en" => &["en_US", "en_GB"],
            "de" => &["de_DE", "de_CH"],
            _ => &[],
        };
        let mut out: Vec<String> = Vec::new();
        let mut add = |s: &str| {
            if !out.iter().any(|o| o == s) {
                out.push(s.to_string());
            }
        };
        for s in pref.iter().filter(|s| fits(s)) {
            add(s);
        }
        for r in regional {
            add(r);
        }
        for s in all.iter().filter(|s| fits(s)) {
            add(s);
        }
        out.truncate(4);
        out
    }

    pub async fn check(app: tauri::AppHandle, lang: String, words: Vec<String>) -> Result<SpellResult, String> {
        on_main(&app, move || {
            let dicts = dictionaries(&lang);
            if dicts.is_empty() {
                return SpellResult::default();
            }
            let sc = NSSpellChecker::sharedSpellChecker();
            let ls: Vec<_> = dicts.iter().map(|d| NSString::from_str(d)).collect();
            let tag = NSSpellChecker::uniqueSpellDocumentTag();
            let mut bad = Vec::new();
            for (i, w) in words.iter().enumerate() {
                let s = NSString::from_str(w);
                let known = |l: &NSString| {
                    let r: NSRange = unsafe { sc.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(&s, 0, Some(l), false, tag, std::ptr::null_mut()) };
                    r.location == objc2_foundation::NSNotFound as usize || r.length == 0
                };
                if ls.iter().any(|l| known(l)) {
                    continue;
                }
                let guesses = sc
                    .guessesForWordRange_inString_language_inSpellDocumentWithTag(NSRange::new(0, s.length()), &s, Some(&ls[0]), tag)
                    .map(|a| a.iter().take(3).map(|g| g.to_string()).collect())
                    .unwrap_or_default();
                bad.push((i, guesses));
            }
            sc.closeSpellDocumentWithTag(tag);
            SpellResult { lang: Some(dicts.join(", ")), bad }
        })
        .await
    }

    pub async fn languages(app: tauri::AppHandle) -> Result<Vec<String>, String> {
        on_main(&app, || {
            let mut v: Vec<String> = available().into_iter().map(|s| s.chars().take(2).collect::<String>()).collect();
            v.sort();
            v.dedup();
            v
        })
        .await
    }
}

#[cfg(windows)]
mod imp {
    use super::SpellResult;
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

    /// Windows names languages by region; the first one the computer has.
    fn tags(lang: &str) -> &'static [&'static str] {
        match lang {
            "da" => &["da-DK"],
            "en" => &["en-GB", "en-US", "en-AU", "en-CA"],
            "de" => &["de-DE", "de-AT", "de-CH"],
            "sv" => &["sv-SE", "sv-FI"],
            "nb" => &["nb-NO", "nn-NO"],
            "fr" => &["fr-FR", "fr-BE", "fr-CA", "fr-CH"],
            "es" => &["es-ES", "es-MX"],
            _ => &[],
        }
    }

    fn factory() -> Result<ISpellCheckerFactory, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())
        }
    }

    /// Every regional checker the computer has for the language (a word is wrong only if none knows it).
    fn checkers(f: &ISpellCheckerFactory, lang: &str) -> Vec<(String, ISpellChecker)> {
        let mut out = Vec::new();
        for t in tags(lang) {
            let h = HSTRING::from(*t);
            let ok = unsafe { f.IsSupported(&h) }.map(|b| b.as_bool()).unwrap_or(false);
            if ok {
                if let Ok(c) = unsafe { f.CreateSpellChecker(&h) } {
                    out.push((t.to_string(), c));
                }
            }
        }
        out
    }

    fn checker(f: &ISpellCheckerFactory, lang: &str) -> Option<(String, ISpellChecker)> {
        for t in tags(lang) {
            let h = HSTRING::from(*t);
            let ok = unsafe { f.IsSupported(&h) }.map(|b| b.as_bool()).unwrap_or(false);
            if ok {
                if let Ok(c) = unsafe { f.CreateSpellChecker(&h) } {
                    return Some((t.to_string(), c));
                }
            }
        }
        None
    }

    fn pwstr(p: PWSTR) -> String {
        let s = unsafe { p.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(p.0 as _)) };
        s
    }

    pub async fn check(_app: tauri::AppHandle, lang: String, words: Vec<String>) -> Result<SpellResult, String> {
        tauri::async_runtime::spawn_blocking(move || {
            let f = factory()?;
            let cs = checkers(&f, &lang);
            let Some((_, c)) = cs.first() else { return Ok(SpellResult::default()) };
            let tag = cs.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join(", ");
            let wrong_in = |c: &ISpellChecker, h: &HSTRING| -> bool {
                let Ok(errors) = (unsafe { c.Check(h) }) else { return false };
                let mut one = None;
                unsafe { errors.Next(&mut one) }.is_ok() && one.is_some()
            };
            let mut bad = Vec::new();
            for (i, w) in words.iter().enumerate() {
                let h = HSTRING::from(w.as_str());
                if !cs.iter().all(|(_, c)| wrong_in(c, &h)) {
                    continue;
                }
                let mut guesses = Vec::new();
                if let Ok(list) = unsafe { c.Suggest(&h) } {
                    for _ in 0..3 {
                        let mut got = [PWSTR::null()];
                        let mut n = 0u32;
                        if unsafe { list.Next(&mut got, Some(&mut n)) }.is_err() || n == 0 {
                            break;
                        }
                        guesses.push(pwstr(got[0]));
                    }
                }
                bad.push((i, guesses));
            }
            Ok(SpellResult { lang: Some(tag), bad })
        })
        .await
        .map_err(|e| e.to_string())?
    }

    pub async fn languages(_app: tauri::AppHandle) -> Result<Vec<String>, String> {
        tauri::async_runtime::spawn_blocking(|| {
            let f = factory()?;
            Ok(["da", "en", "de", "sv", "nb", "fr", "es"].iter().filter(|l| checker(&f, l).is_some()).map(|l| l.to_string()).collect())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use super::SpellResult;
    pub async fn check(_app: tauri::AppHandle, _lang: String, _words: Vec<String>) -> Result<SpellResult, String> {
        Ok(SpellResult::default())
    }
    pub async fn languages(_app: tauri::AppHandle) -> Result<Vec<String>, String> {
        Ok(vec![])
    }
}
