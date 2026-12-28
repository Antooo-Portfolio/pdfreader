//! Phase 2, correcteur orthographique de Windows.
#![cfg(windows)]

use pdfreader_engine::spelling;

/// Mot désigné par une faute.
fn word(texts: &[String], m: &spelling::Mistake) -> String {
    let wide: Vec<u16> = texts[m.text].encode_utf16().collect();
    String::from_utf16(&wide[m.start as usize..(m.start + m.length) as usize]).unwrap()
}

#[test]
fn mistakes_are_found_where_they_are() {
    let known = spelling::languages().unwrap();
    println!("{known:?}");
    assert_eq!(spelling::check("xx-XX", &["mot".into()]).unwrap_err().to_string(), "spell_language");
    let cases = [
        ("fr-FR", ["Le 😀 locataire paie un loier mensuel.", "Aucune faute ici, à Œuvres près.", "Le le contrat est\nsigné, avec une fote."], vec![(0, "loier"), (2, "fote")], "loyer"),
        ("en-US", ["The 😀 tenant pays a monthly rennt.", "Nothing wrong here.", "The the contract is\nsigned with a mistakke."], vec![(0, "rennt"), (2, "mistakke")], "rent"),
    ];
    for (language, texts, expected, best) in cases {
        if !known.iter().any(|k| k == language) {
            eprintln!("{language} absent de ce Windows : cas ignoré");
            continue;
        }
        let texts = texts.map(String::from);
        let found = spelling::check(language, &texts).unwrap();
        println!("{language} {found:?}");
        let words: Vec<(usize, String)> = found.iter().filter(|m| !m.repeated).map(|m| (m.text, word(&texts, m))).collect();
        assert_eq!(words, expected.iter().map(|(t, w)| (*t, w.to_string())).collect::<Vec<_>>());
        let twice: Vec<String> = found.iter().filter(|m| m.repeated).map(|m| word(&texts, m)).collect();
        assert_eq!(twice, [if language == "fr-FR" { "le" } else { "the" }]);
        let proposed = spelling::suggest(language, expected[0].1).unwrap();
        println!("{proposed:?}");
        assert!(proposed.iter().any(|p| p == best) && proposed.len() <= 20);
    }
}
