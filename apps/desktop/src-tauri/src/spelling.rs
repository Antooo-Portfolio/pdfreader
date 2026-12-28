//! Correcteur orthographique de Windows, pour les textes que l'interface lui donne.

use pdfreader_engine::spelling::{self, Mistake};

use crate::scan::apart;

#[tauri::command]
pub async fn spell_languages() -> Result<Vec<String>, String> {
    apart(spelling::languages).await
}

#[tauri::command]
pub async fn spell_check(language: String, texts: Vec<String>) -> Result<Vec<Mistake>, String> {
    apart(move || spelling::check(&language, &texts)).await
}

#[tauri::command]
pub async fn spell_suggest(language: String, word: String) -> Result<Vec<String>, String> {
    apart(move || spelling::suggest(&language, &word)).await
}

/// Ajoute un mot au dictionnaire personnel de Windows ; jamais pendant les essais.
#[tauri::command]
pub async fn spell_learn(language: String, word: String) -> Result<(), String> {
    if crate::e2e_enabled() {
        return Ok(());
    }
    apart(move || spelling::learn(&language, &word)).await
}
