//! Correcteur orthographique de Windows (ISpellChecker), avec les langues installées sur l'ordinateur.
//! Tout se passe sur place : rien n'est envoyé.

use anyhow::{Result, anyhow};
use serde::Serialize;
use windows::Win32::Globalization::{CORRECTIVE_ACTION_DELETE, CORRECTIVE_ACTION_REPLACE, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IEnumString};
use windows::core::{HSTRING, PWSTR};

/// Texte étudié, au plus (unités UTF-16, tous textes compris).
const MAX_TEXT: usize = 2_000_000;
/// Windows range parfois la bonne correction assez loin (« loyer » est dixième pour « loier »).
const MAX_SUGGESTIONS: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mistake {
    /// Rang du texte où se trouve la faute.
    pub text: usize,
    /// Place dans ce texte, en unités UTF-16 (celles de JavaScript).
    pub start: u32,
    pub length: u32,
    /// Mot répété, à retirer.
    pub repeated: bool,
    /// Correction sûre donnée par Windows (« qeu » → « que »).
    pub replacement: Option<String>,
}

/// COM pour la durée d'un appel : chaque appel vient d'un fil différent.
struct Com;

impl Com {
    fn new() -> Result<Com> {
        // SAFETY : pendant dans `drop`, sur le même fil ; les objets sont lâchés avant.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Com)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY : l'initialisation de `new` a réussi.
        unsafe { CoUninitialize() }
    }
}

fn factory() -> Result<ISpellCheckerFactory> {
    // SAFETY : COM est initialisé par l'appelant.
    Ok(unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)? })
}

fn checker(language: &str) -> Result<ISpellChecker> {
    let language = HSTRING::from(language);
    let factory = factory()?;
    // SAFETY : la chaîne vit pendant les appels.
    unsafe {
        if !factory.IsSupported(&language)?.as_bool() {
            return Err(anyhow!("spell_language"));
        }
        Ok(factory.CreateSpellChecker(&language)?)
    }
}

/// Chaîne rendue par Windows, à libérer.
fn take(s: PWSTR) -> String {
    // SAFETY : chaîne terminée par un zéro, allouée par COM pour l'appelant.
    unsafe {
        let text = s.to_string().unwrap_or_default();
        CoTaskMemFree(Some(s.0.cast()));
        text
    }
}

fn all(list: IEnumString, most: usize) -> Vec<String> {
    let mut out = Vec::new();
    while out.len() < most {
        let mut one = [PWSTR::null()];
        // SAFETY : une seule place demandée, lue seulement si elle a été remplie.
        let _ = unsafe { list.Next(&mut one, None) };
        if one[0].is_null() {
            break;
        }
        out.push(take(one[0]));
    }
    out
}

/// Langues que Windows sait vérifier (« fr-FR », « en-US »…).
pub fn languages() -> Result<Vec<String>> {
    let _com = Com::new()?;
    let list = unsafe { factory()?.SupportedLanguages()? };
    Ok(all(list, 200))
}

/// Fautes de plusieurs textes, dans l'ordre.
pub fn check(language: &str, texts: &[String]) -> Result<Vec<Mistake>> {
    let _com = Com::new()?;
    let checker = checker(language)?;
    let mut found = Vec::new();
    let mut read = 0;
    for (i, text) in texts.iter().enumerate() {
        read += text.len();
        if read > MAX_TEXT {
            break;
        }
        // Un zéro couperait le texte ; remplacé, les places restent justes.
        let wide = HSTRING::from(text.replace('\0', " "));
        // SAFETY : interfaces valides ; `Next` ne remplit `error` que s'il rend une faute.
        unsafe {
            let list = checker.Check(&wide)?;
            loop {
                let mut error = None;
                let _ = list.Next(&mut error);
                let Some(e) = error else { break };
                let action = e.CorrectiveAction()?;
                let replacement = if action == CORRECTIVE_ACTION_REPLACE { Some(take(e.Replacement()?)).filter(|r| !r.is_empty()) } else { None };
                found.push(Mistake { text: i, start: e.StartIndex()?, length: e.Length()?, repeated: action == CORRECTIVE_ACTION_DELETE, replacement });
            }
        }
    }
    Ok(found)
}

/// Corrections proposées, la meilleure d'abord.
pub fn suggest(language: &str, word: &str) -> Result<Vec<String>> {
    let _com = Com::new()?;
    let list = unsafe { checker(language)?.Suggest(&HSTRING::from(word))? };
    Ok(all(list, MAX_SUGGESTIONS).into_iter().filter(|s| s != word).collect())
}

/// Ajoute un mot au dictionnaire personnel de Windows, commun aux autres logiciels.
pub fn learn(language: &str, word: &str) -> Result<()> {
    let _com = Com::new()?;
    // SAFETY : interface valide, chaîne vivante.
    unsafe { checker(language)?.Add(&HSTRING::from(word))? };
    Ok(())
}
