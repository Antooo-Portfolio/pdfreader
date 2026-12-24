//! Lecture du flux de contenu d'une page pour le retoucher sur place, octet par octet.
//!
//! PDFium sait régénérer le contenu d'une page, mais il y perd ce qu'il ne sait pas réécrire
//! (dégradés, images en ligne). Ici, le flux est seulement parcouru : chaque dessin d'image est repéré
//! avec sa position dans le texte du flux, sa matrice et les découpes en vigueur. L'appelant ne
//! remplace que les octets concernés ; tout le reste de la page est gardé tel quel.

/// Matrice PDF (a, b, c, d, e, f), en vecteurs lignes.
pub type Matrix = [f64; 6];
pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `first` puis `then`.
pub fn mul(first: &Matrix, then: &Matrix) -> Matrix {
    let (m, n) = (first, then);
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

pub fn invert(m: &Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    Some([
        m[3] / det,
        -m[1] / det,
        -m[2] / det,
        m[0] / det,
        (m[2] * m[5] - m[3] * m[4]) / det,
        (m[1] * m[4] - m[0] * m[5]) / det,
    ])
}

pub fn point(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// Rectangle [gauche, bas, droite, haut] qui contient l'image de `r` par `m`.
pub fn bbox(m: &Matrix, r: &[f64; 4]) -> [f64; 4] {
    let mut out = EMPTY;
    for (x, y) in [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])] {
        let (x, y) = point(m, x, y);
        grow(&mut out, x, y);
    }
    out
}

const EMPTY: [f64; 4] = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];

fn grow(r: &mut [f64; 4], x: f64, y: f64) {
    *r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
}

/// Nombre écrit dans un flux : pas d'exposant, zéros inutiles retirés.
pub fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.into() }
}

pub fn cm(m: &Matrix) -> String {
    format!("{} cm", m.iter().map(|v| num(*v)).collect::<Vec<_>>().join(" "))
}

/// Niveau d'état graphique (q … Q). Le niveau 0 est la page.
#[derive(Debug)]
pub struct Level {
    pub parent: Option<usize>,
    /// Début du « q ».
    pub start: usize,
    /// Fin du « Q » (absent : jamais refermé).
    pub end: Option<usize>,
    /// Matrice à l'entrée.
    pub ctm: Matrix,
    /// Dessins contenus, niveaux intérieurs compris.
    pub paints: usize,
    /// Découpes posées à ce niveau : position et rectangle englobant (repère de la page).
    pub clips: Vec<(usize, [f64; 4])>,
    /// Opérateurs d'état posés à ce niveau (matrice, couleurs, transparence) : octets [début, fin).
    pub state: Vec<(usize, usize)>,
}

/// Dessin d'un XObject (« /Nom Do ») ou d'une image en ligne (« BI … EI », sans nom).
#[derive(Debug)]
pub struct Draw {
    pub start: usize,
    pub end: usize,
    pub name: Option<Vec<u8>>,
    pub ctm: Matrix,
    pub level: usize,
}

/// Ce que dessine un opérateur.
#[derive(Debug, PartialEq)]
pub enum Kind {
    /// Dernier octet de l'opérateur : `j` (Tj), `J` (TJ), `'` ou `"`.
    Text(u8),
    /// Début du tracé, et s'il pose aussi une découpe.
    Path { from: Option<usize>, clip: bool },
    Shading,
    /// XObject nommé, ou image en ligne (sans nom).
    Object(Option<Vec<u8>>),
}

/// Opérateur qui dessine, opérandes comprises (sauf pour un tracé : l'opérateur seul).
#[derive(Debug)]
pub struct Op {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    pub ctm: Matrix,
    /// Bloc de texte qui le contient : position du BT et matrice à cet endroit.
    pub block: Option<(usize, Matrix)>,
    /// Opérandes numériques.
    pub args: Vec<f64>,
    /// Contenus marqués qui l'entourent (rangs dans [`Scan::marks`]).
    pub marks: Vec<usize>,
}

/// Début d'un contenu marqué avec propriétés (« /Nom propriétés BDC »).
#[derive(Debug)]
pub struct Mark {
    pub start: usize,
    pub end: usize,
    /// Noms donnés en opérandes : l'étiquette, puis celui des propriétés si elles sont rangées à part.
    pub names: Vec<Vec<u8>>,
    /// Position après le « EMC » qui le ferme (absent : jamais refermé).
    pub close: Option<usize>,
}

#[derive(Debug)]
pub struct Scan {
    /// Tous les dessins, dans l'ordre.
    pub ops: Vec<Op>,
    pub marks: Vec<Mark>,
    pub levels: Vec<Level>,
    pub draws: Vec<Draw>,
    /// Niveaux restés ouverts à la fin.
    pub open: usize,
}

impl Scan {
    /// Niveaux qui contiennent `level`, de la page vers l'intérieur (lui compris).
    pub fn chain(&self, level: usize) -> Vec<usize> {
        let mut v = vec![level];
        let mut cur = level;
        while let Some(p) = self.levels[cur].parent {
            v.push(p);
            cur = p;
        }
        v.reverse();
        v
    }
}

fn white(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}
fn delim(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

enum Tok {
    Num(f64),
    Name(Vec<u8>),
    /// Chaîne, tableau ou dictionnaire.
    Other,
    Op(Vec<u8>),
}

struct Lexer<'a> {
    s: &'a [u8],
    at: usize,
}

impl Lexer<'_> {
    fn skip_space(&mut self) {
        while let Some(&c) = self.s.get(self.at) {
            if white(c) {
                self.at += 1;
            } else if c == b'%' {
                while self.s.get(self.at).is_some_and(|c| !matches!(c, 10 | 13)) {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
    }

    fn string(&mut self) {
        let mut depth = 0i32;
        while let Some(&c) = self.s.get(self.at) {
            self.at += 1;
            match c {
                b'\\' => self.at += 1,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth <= 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// Jeton suivant et sa position de départ.
    fn next(&mut self) -> Option<(usize, Tok)> {
        self.skip_space();
        let start = self.at;
        let c = *self.s.get(start)?;
        let tok = match c {
            b'(' => {
                self.string();
                Tok::Other
            }
            b'<' if self.s.get(start + 1) == Some(&b'<') => {
                self.at += 2;
                self.group(true);
                Tok::Other
            }
            b'<' => {
                while self.s.get(self.at).is_some_and(|c| *c != b'>') {
                    self.at += 1;
                }
                self.at += 1;
                Tok::Other
            }
            b'[' => {
                self.at += 1;
                self.group(false);
                Tok::Other
            }
            b'/' => {
                self.at += 1;
                let mut n = Vec::new();
                while let Some(&c) = self.s.get(self.at).filter(|c| !white(**c) && !delim(**c)) {
                    let hex = |i: usize| self.s.get(i).and_then(|c| (*c as char).to_digit(16));
                    if c == b'#'
                        && let (Some(h), Some(l)) = (hex(self.at + 1), hex(self.at + 2))
                    {
                        n.push((h * 16 + l) as u8);
                        self.at += 3;
                    } else {
                        n.push(c);
                        self.at += 1;
                    }
                }
                Tok::Name(n)
            }
            c if delim(c) => {
                self.at += 1;
                Tok::Other
            }
            _ => {
                while self.s.get(self.at).is_some_and(|c| !white(*c) && !delim(*c)) {
                    self.at += 1;
                }
                let w = &self.s[start..self.at];
                match std::str::from_utf8(w).ok().filter(|_| matches!(w[0], b'0'..=b'9' | b'+' | b'-' | b'.')).and_then(|t| t.parse::<f64>().ok()) {
                    Some(v) if v.is_finite() => Tok::Num(v),
                    _ if matches!(w[0], b'0'..=b'9' | b'+' | b'-' | b'.') => Tok::Num(0.0),
                    _ => Tok::Op(w.to_vec()),
                }
            }
        };
        Some((start, tok))
    }

    /// Contenu d'un tableau ou d'un dictionnaire, jusqu'à sa fermeture.
    fn group(&mut self, dict: bool) {
        loop {
            self.skip_space();
            match self.s.get(self.at) {
                None => return,
                Some(b']') if !dict => {
                    self.at += 1;
                    return;
                }
                Some(b'>') if dict && self.s.get(self.at + 1) == Some(&b'>') => {
                    self.at += 2;
                    return;
                }
                _ => {
                    if self.next().is_none() {
                        return;
                    }
                }
            }
        }
    }

    /// Image en ligne : du « BI » (déjà lu) à la fin du « EI ».
    fn inline_image(&mut self) -> bool {
        // Dictionnaire, jusqu'à ID.
        loop {
            match self.next() {
                None => return false,
                Some((_, Tok::Op(o))) if o == b"ID" => break,
                Some(_) => {}
            }
        }
        // Données binaires : « EI » isolé, suivi de contenu lisible.
        let mut i = self.at + 1;
        while i + 1 < self.s.len() {
            if self.s[i] == b'E' && self.s[i + 1] == b'I' && (white(self.s[i - 1]) || self.s[i - 1] == b'>') && self.s.get(i + 2).is_none_or(|c| white(*c)) {
                let tail = &self.s[(i + 2).min(self.s.len())..(i + 14).min(self.s.len())];
                if tail.iter().all(|c| white(*c) || (32..127).contains(c)) {
                    self.at = i + 2;
                    return true;
                }
            }
            i += 1;
        }
        false
    }
}

/// Parcourt un flux de contenu. Les « Q » en trop (sans « q ») sont effacés de `s` : PDFium les
/// ignore, mais ils fermeraient un niveau que l'appelant ajouterait autour de la page.
pub fn scan(s: &mut [u8]) -> Scan {
    scan_from(s, IDENTITY)
}

/// Comme [`scan`], avec une matrice de départ (celle d'un groupe).
pub fn scan_from(s: &mut [u8], ctm: Matrix) -> Scan {
    let mut ops = Vec::new();
    let mut block = None;
    let mut path_from: Option<usize> = None;
    let mut marks = Vec::new();
    // Contenus marqués ouverts ; sans propriétés : None.
    let mut inside: Vec<Option<usize>> = Vec::new();
    let mut names: Vec<Vec<u8>> = Vec::new();
    let mut levels = vec![Level { parent: None, start: 0, end: None, ctm, paints: 0, clips: Vec::new(), state: Vec::new() }];
    let mut draws = Vec::new();
    let mut extra: Vec<usize> = Vec::new();
    let mut cur = 0usize;
    let mut ctm = ctm;
    let mut stack: Vec<Matrix> = Vec::new();
    let mut nums: Vec<f64> = Vec::new();
    let mut name: Option<Vec<u8>> = None;
    let mut first: Option<usize> = None;
    // Tracé en cours (repère de la page) et découpe demandée (W) pour sa fin.
    let mut path = EMPTY;
    let mut clip = false;
    let mut lx = Lexer { s: &*s, at: 0 };
    while let Some((start, tok)) = lx.next() {
        let op = match tok {
            Tok::Op(o) => o,
            t => {
                first.get_or_insert(start);
                match t {
                    Tok::Num(v) => nums.push(v),
                    Tok::Name(n) => {
                        names.push(n.clone());
                        name = Some(n);
                    }
                    _ => {}
                }
                continue;
            }
        };
        let from = first.take().unwrap_or(start);
        let args = std::mem::take(&mut nums);
        let arg_name = name.take();
        let arg_names = std::mem::take(&mut names);
        let mut paint = false;
        let mut kind = None;
        if matches!(op.as_slice(), b"m" | b"l" | b"c" | b"v" | b"y" | b"re") {
            path_from.get_or_insert(from);
        }
        let mut end_path = false;
        match op.as_slice() {
            b"q" => {
                stack.push(ctm);
                levels.push(Level { parent: Some(cur), start, end: None, ctm, paints: 0, clips: Vec::new(), state: Vec::new() });
                cur = levels.len() - 1;
            }
            b"Q" => match stack.pop() {
                Some(m) => {
                    ctm = m;
                    levels[cur].end = Some(lx.at);
                    cur = levels[cur].parent.unwrap_or(0);
                }
                None => extra.push(start),
            },
            b"cm" => {
                if let [a, b, c, d, e, f] = args[..] {
                    ctm = mul(&[a, b, c, d, e, f], &ctm);
                }
                levels[cur].state.push((from, lx.at));
            }
            b"gs" | b"g" | b"rg" | b"k" | b"cs" | b"sc" | b"scn" | b"G" | b"RG" | b"K" | b"CS" | b"SC" | b"SCN" | b"ri" | b"i" => levels[cur].state.push((from, lx.at)),
            b"m" | b"l" | b"c" | b"v" | b"y" => {
                for p in args.as_chunks::<2>().0 {
                    let (x, y) = point(&ctm, p[0], p[1]);
                    grow(&mut path, x, y);
                }
            }
            b"re" => {
                if let [x, y, w, h] = args[..] {
                    let r = bbox(&ctm, &[x, y, x + w, y + h]);
                    grow(&mut path, r[0], r[1]);
                    grow(&mut path, r[2], r[3]);
                }
            }
            b"W" | b"W*" => clip = true,
            b"n" => end_path = true,
            b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"S" | b"s" => {
                paint = true;
                end_path = true;
                kind = Some((start, Kind::Path { from: path_from, clip }));
            }
            b"BMC" => inside.push(None),
            b"BDC" => {
                inside.push(Some(marks.len()));
                marks.push(Mark { start: from, end: lx.at, names: arg_names, close: None });
            }
            b"EMC" => {
                if let Some(Some(m)) = inside.pop() {
                    let m: &mut Mark = &mut marks[m];
                    m.close = Some(lx.at);
                }
            }
            b"BT" => block = Some((from, ctm)),
            b"ET" => block = None,
            b"sh" => {
                paint = true;
                kind = Some((from, Kind::Shading));
            }
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                paint = true;
                kind = Some((from, Kind::Text(op[op.len() - 1])));
            }
            b"Do" => {
                paint = true;
                let name = arg_name.unwrap_or_default();
                kind = Some((from, Kind::Object(Some(name.clone()))));
                draws.push(Draw { start: from, end: lx.at, name: Some(name), ctm, level: cur });
            }
            b"BI" => {
                if !lx.inline_image() {
                    break;
                }
                paint = true;
                kind = Some((from, Kind::Object(None)));
                draws.push(Draw { start: from, end: lx.at, name: None, ctm, level: cur });
            }
            _ => {}
        }
        if let Some((start, kind)) = kind {
            ops.push(Op { kind, start, end: lx.at, ctm, block, args, marks: inside.iter().flatten().copied().collect() });
        }
        if end_path {
            path_from = None;
            if clip {
                levels[cur].clips.push((start, path));
            }
            clip = false;
            path = EMPTY;
        }
        if paint {
            let mut l = Some(cur);
            while let Some(i) = l {
                levels[i].paints += 1;
                l = levels[i].parent;
            }
        }
    }
    for at in extra {
        s[at] = b' ';
    }
    Scan { ops, marks, levels, draws, open: stack.len() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_a_stream() {
        let mut s = b"Q 1 0 0 1 5 5 cm q 0 0 100 100 re W n % (Q) q\nq 50 0 0 50 10 10 cm /Im#31 Do Q (a\\)Q q) Tj Q\nBI /W 1 /H 1 ID \x00EI\xff\x01 EI q".to_vec();
        let r = scan(&mut s);
        assert_eq!(s[0], b' ');
        assert_eq!(r.open, 1);
        assert_eq!(r.draws.len(), 2);
        assert_eq!(r.ops.iter().map(|o| &o.kind).collect::<Vec<_>>(), [&Kind::Object(Some(b"Im1".to_vec())), &Kind::Text(b'j'), &Kind::Object(None)]);
        let d = &r.draws[0];
        assert_eq!(d.name.as_deref(), Some(&b"Im1"[..]));
        assert_eq!(&s[d.start..d.end], b"/Im#31 Do");
        assert_eq!(d.ctm, [50.0, 0.0, 0.0, 50.0, 15.0, 15.0]);
        let chain = r.chain(d.level);
        assert_eq!(chain.len(), 3);
        assert_eq!(r.levels[chain[1]].paints, 2);
        assert_eq!(r.levels[chain[2]].paints, 1);
        assert_eq!(r.levels[chain[1]].clips[0].1, [5.0, 5.0, 105.0, 105.0]);
        assert!(r.draws[1].name.is_none() && s[..r.draws[1].end].ends_with(b" EI"));
        let m = [2.0, 1.0, -1.0, 3.0, 7.0, -4.0];
        let i = mul(&m, &invert(&m).unwrap());
        assert!(i.iter().zip(IDENTITY).all(|(a, b)| (a - b).abs() < 1e-9), "{i:?}");
        assert_eq!(cm(&[1.0, 0.0, -0.0000001, 0.5, 12.25, -3.0]), "1 0 0 0.5 12.25 -3 cm");
    }
}
