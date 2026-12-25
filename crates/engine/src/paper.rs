//! Lecture d'une page numérisée à partir de ses seuls pixels : inclinaison du texte, couleur du
//! papier (jauni, ombré), points de poussière et bords noirs du scanner. Rien ici ne connaît le PDF
//! (voir `scans`).

/// Image en niveaux de gris (`depth` = 1) ou en couleurs (3), haut en premier.
#[derive(Clone)]
pub(crate) struct Pixels {
    pub w: usize,
    pub h: usize,
    pub depth: usize,
    pub data: Vec<u8>,
}

fn light(p: &[u8]) -> u8 {
    match p {
        [r, g, b] => ((*r as u32 * 77 + *g as u32 * 150 + *b as u32 * 29) >> 8) as u8,
        _ => p[0],
    }
}

impl Pixels {
    /// Clarté de chaque pixel.
    pub fn gray(&self) -> Vec<u8> {
        if self.depth == 1 { self.data.clone() } else { self.data.as_chunks::<3>().0.iter().map(|q| light(q)).collect() }
    }

    pub fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let i = (y * self.w + x) * self.depth;
        [0, 1, 2].map(|k| self.data[i + k.min(self.depth - 1)] as f32)
    }

    fn paint(&mut self, i: usize, c: [f32; 3]) {
        let d = self.depth;
        for (k, v) in self.data[i * d..(i + 1) * d].iter_mut().enumerate() {
            *v = c[k] as u8;
        }
    }
}

/// Traite les lignes d'une image sur plusieurs fils à la fois ; `work` reçoit le numéro de la ligne.
fn each_row(data: &mut [u8], row: usize, work: impl Fn(usize, &mut [u8]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
    let share = (data.len() / row).div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (n, part) in data.chunks_mut(share * row).enumerate() {
            let work = &work;
            s.spawn(move || part.chunks_exact_mut(row).enumerate().for_each(|(y, line)| work(n * share + y, line)));
        }
    });
}

/// Image redessinée (interpolation bicubique) : le point (x, y) de la nouvelle vient du point
/// `m`(x, y) de l'ancienne ; `size` : sa taille. Hors de l'ancienne : `outside`.
pub(crate) fn resample(p: &Pixels, size: (usize, usize), m: &[f64; 6], outside: impl Fn(usize, usize) -> [f32; 3] + Sync) -> Pixels {
    let (w, h, d) = (p.w as isize, p.h as isize, p.depth);
    // Poids des quatre voisins (Catmull-Rom).
    let weights = |t: f32| [((-0.5 * t + 1.0) * t - 0.5) * t, (1.5 * t - 2.5) * t * t + 1.0, ((-1.5 * t + 2.0) * t + 0.5) * t, (0.5 * t - 0.5) * t * t];
    let mut data = vec![0u8; size.0 * size.1 * d];
    each_row(&mut data, size.0 * d, |y, line| {
        for (x, q) in line.chunks_exact_mut(d).enumerate() {
            let (u, v) = (x as f64 + 0.5, y as f64 + 0.5);
            let (sx, sy) = ((m[0] * u + m[2] * v + m[4] - 0.5) as f32, (m[1] * u + m[3] * v + m[5] - 0.5) as f32);
            let (ix, iy) = (sx.floor() as isize, sy.floor() as isize);
            if ix < -1 || iy < -1 || ix >= w || iy >= h {
                let c = outside((ix.max(0) as usize).min(p.w - 1), (iy.max(0) as usize).min(p.h - 1));
                (0..d).for_each(|k| q[k] = c[k] as u8);
                continue;
            }
            let (wx, wy) = (weights(sx - sx.floor()), weights(sy - sy.floor()));
            let mut sum = [0f32; 3];
            for (j, b) in wy.iter().enumerate() {
                let row = (iy - 1 + j as isize).clamp(0, h - 1) as usize * p.w;
                for (i, a) in wx.iter().enumerate() {
                    let at = (row + (ix - 1 + i as isize).clamp(0, w - 1) as usize) * d;
                    sum.iter_mut().zip(&p.data[at..at + d]).for_each(|(s, v)| *s += *v as f32 * a * b);
                }
            }
            (0..d).for_each(|k| q[k] = sum[k].clamp(0.0, 255.0).round() as u8);
        }
    });
    Pixels { w: size.0, h: size.1, depth: d, data }
}

/* ---------------------------------------------------------------- taches d'encre */

/// Morceau de ligne (de `x0` à `x1` exclu) d'une tache.
struct Run {
    y: usize,
    x0: usize,
    x1: usize,
    blob: usize,
}

/// Tache : pixels d'encre qui se touchent (cadre, bords droit et bas exclus).
#[derive(Clone, Copy)]
struct Blob {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    area: usize,
}

impl Blob {
    fn side(&self) -> usize {
        (self.x1 - self.x0).max(self.y1 - self.y0)
    }
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn blobs(w: usize, h: usize, dark: impl Fn(usize) -> bool) -> (Vec<Blob>, Vec<Run>) {
    let mut runs: Vec<Run> = Vec::new();
    let mut parent: Vec<usize> = Vec::new();
    let mut above = 0..0;
    for y in 0..h {
        let first = runs.len();
        let mut x = 0;
        while x < w {
            if !dark(y * w + x) {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < w && dark(y * w + x) {
                x += 1;
            }
            parent.push(runs.len());
            runs.push(Run { y, x0, x1: x, blob: 0 });
        }
        // Morceaux de la ligne du dessus qui se touchent, coins compris.
        let mut a = above.start;
        for i in first..runs.len() {
            while a < above.end && runs[a].x1 < runs[i].x0 {
                a += 1;
            }
            let mut k = a;
            while k < above.end && runs[k].x0 <= runs[i].x1 {
                let (p, q) = (root(&mut parent, k), root(&mut parent, i));
                parent[p.max(q)] = p.min(q);
                k += 1;
            }
        }
        above = first..runs.len();
    }
    let mut number = vec![usize::MAX; runs.len()];
    let mut out: Vec<Blob> = Vec::new();
    for (i, r) in runs.iter_mut().enumerate() {
        let p = root(&mut parent, i);
        if number[p] == usize::MAX {
            number[p] = out.len();
            out.push(Blob { x0: r.x0, y0: r.y, x1: r.x1, y1: r.y + 1, area: 0 });
        }
        r.blob = number[p];
        let b = &mut out[r.blob];
        *b = Blob { x0: b.x0.min(r.x0), y0: b.y0, x1: b.x1.max(r.x1), y1: r.y + 1, area: b.area + r.x1 - r.x0 };
    }
    (out, runs)
}

/* ---------------------------------------------------------------- inclinaison */

/// Inclinaison cherchée jusqu'à cet angle, en degrés.
const LIMIT: f32 = 15.0;

/// Inclinaison d'une page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Skew {
    /// Degrés, positifs si la page penche dans le sens des aiguilles d'une montre.
    pub angle: f32,
    /// Lignes de texte verticales (page tournée d'un quart de tour) ?
    pub sideways: bool,
}

/// Encre d'une page à l'éclairage inégal : plus sombre que ce qui l'entoure.
fn ink(g: &[u8], w: usize, h: usize) -> Vec<bool> {
    let r = (w.max(h) / 40).max(8);
    let mut sums = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut line = 0u32;
        for x in 0..w {
            line += g[y * w + x] as u32;
            sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1].wrapping_add(line);
        }
    }
    let mut out = vec![false; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let at = |x: usize, y: usize| sums[y * (w + 1) + x];
            let sum = at(x1, y1).wrapping_sub(at(x0, y1)).wrapping_sub(at(x1, y0)).wrapping_add(at(x0, y0));
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            out[y * w + x] = (g[y * w + x] as u32 + 6) * n * 100 < sum.saturating_mul(80).max(1) || g[y * w + x] < 24;
        }
    }
    out
}

/// Resserrement des points sur des lignes d'inclinaison `a` (bandes de `bin` pixels).
fn gathered(points: &[(f32, f32)], a: f32, bin: f32, bins: &mut Vec<f32>) -> f32 {
    let (s, c) = a.to_radians().sin_cos();
    let along = |p: &(f32, f32)| (p.1 * c - p.0 * s) / bin;
    let low = points.iter().map(along).fold(f32::MAX, f32::min);
    let high = points.iter().map(along).fold(f32::MIN, f32::max);
    bins.clear();
    bins.resize((high - low) as usize + 3, 0.0);
    for p in points {
        let v = along(p) - low;
        let k = v as usize;
        bins[k] += 1.0 - v.fract();
        bins[k + 1] += v.fract();
    }
    bins.iter().map(|v| v * v).sum()
}

/// Angle où les points s'alignent le mieux, et de combien il l'emporte sur les autres.
fn aligned(points: &[(f32, f32)]) -> Option<(f32, f32)> {
    let mut bins = Vec::new();
    let steps = (LIMIT * 10.0) as i32;
    let scores: Vec<f32> = (-steps..=steps).map(|k| gathered(points, k as f32 / 10.0, 2.0, &mut bins)).collect();
    let best = (0..scores.len()).max_by(|a, b| scores[*a].total_cmp(&scores[*b]))?;
    // Au bord de la plage : le vrai maximum est sans doute ailleurs.
    if best < 3 || best + 3 >= scores.len() {
        return None;
    }
    let rival = (0..scores.len()).filter(|k| k.abs_diff(best) > 15).map(|k| scores[k]).fold(0f32, f32::max);
    let trust = scores[best] / rival.max(1.0);
    let coarse = best as f32 / 10.0 - LIMIT;
    let fine = (-15..=15).map(|k| coarse + k as f32 / 100.0).map(|a| (gathered(points, a, 1.0, &mut bins), a)).max_by(|a, b| a.0.total_cmp(&b.0))?.1;
    Some((refined(points, fine), trust))
}

/// Pente commune des lignes de points, par moindres carrés.
fn refined(points: &[(f32, f32)], a: f32) -> f32 {
    let (s, c) = a.to_radians().sin_cos();
    let mut turned: Vec<(f64, f64)> = points.iter().map(|(x, y)| ((x * c + y * s) as f64, (y * c - x * s) as f64)).collect();
    turned.sort_by(|a, b| a.1.total_cmp(&b.1));
    let width = points.iter().map(|p| p.0).fold(f32::MIN, f32::max) - points.iter().map(|p| p.0).fold(f32::MAX, f32::min);
    let (mut xy, mut xx) = (0.0, 0.0);
    for line in turned.chunk_by(|a, b| b.1 - a.1 < 0.8) {
        let n = line.len() as f64;
        let (mx, my) = (line.iter().map(|p| p.0).sum::<f64>() / n, line.iter().map(|p| p.1).sum::<f64>() / n);
        let span = line.iter().map(|p| p.0).fold(f64::MIN, f64::max) - line.iter().map(|p| p.0).fold(f64::MAX, f64::min);
        let thick = line[line.len() - 1].1 - line[0].1;
        if line.len() >= 6 && span > width as f64 * 0.2 && thick < 6.0 {
            xy += line.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>();
            xx += line.iter().map(|p| (p.0 - mx).powi(2)).sum::<f64>();
        }
    }
    let more = if xx > 0.0 { (xy / xx).atan().to_degrees() as f32 } else { 0.0 };
    if more.abs() < 0.15 { a + more } else { a }
}

/// Inclinaison du texte (sinon des traits) d'une page rendue à `dpi` ; None : rien d'assez net.
pub(crate) fn skew(g: &[u8], w: usize, h: usize, dpi: f32) -> Option<Skew> {
    // Texte clair sur fond foncé : lu en négatif.
    let negative: Vec<u8>;
    let g = if g.iter().step_by(7).filter(|v| **v < 110).count() * 7 * 2 > g.len() {
        negative = g.iter().map(|v| 255 - v).collect();
        &negative[..]
    } else {
        g
    };
    let mask = ink(g, w, h);
    let (all, _) = blobs(w, h, |i| mask[i]);
    let mm = dpi / 25.4;
    // Lettres et mots collés : ni poussière, ni trait, ni photo, ni bord de la feuille.
    let inside = |b: &Blob| b.x0 > 2 && b.y0 > 2 && b.x1 + 2 < w && b.y1 + 2 < h;
    let letter = |b: &&Blob| {
        let (bw, bh) = ((b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32);
        inside(b) && bw.max(bh) >= 0.9 * mm && bw.min(bh) >= 0.25 * mm && bw.min(bh) <= 9.0 * mm && bw.max(bh) <= 25.0 * mm && b.area >= 6
    };
    let letters: Vec<Blob> = all.iter().filter(letter).copied().collect();
    let mid = |a: usize, b: usize| (a + b) as f32 / 2.0;
    // Bord d'une lettre, au dixième de pixel : le gris du contour dit où l'encre s'arrête. Au pixel
    // près, une ligne presque droite aurait une marche, prise pour une pente.
    let limit = |b: &Blob, side: usize| -> f32 {
        let at = |x: usize, y: usize| g[y * w + x] as f32;
        let core = (b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).map(|(x, y)| at(x, y)).fold(255.0, f32::min);
        // Pixels du bord, celui d'avant vers l'intérieur, les deux d'après vers l'extérieur.
        let (from, to) = if side < 2 { (b.x0, b.x1) } else { (b.y0, b.y1) };
        let cell = |i: usize, d: isize| match side {
            0 => (i, (b.y1 as isize - 1 + d) as usize),
            1 => (i, (b.y0 as isize - d) as usize),
            2 => ((b.x0 as isize - d) as usize, i),
            _ => ((b.x1 as isize - 1 + d) as usize, i),
        };
        let (mut sum, mut n) = (0.0, 0.0);
        for i in from..to {
            let (x, y) = cell(i, 0);
            if mask[y * w + x] {
                let v = |d: isize| {
                    let (x, y) = cell(i, d);
                    at(x, y)
                };
                let paper = v(2).max(v(1)).max(core + 1.0);
                sum += [0, 1].iter().map(|d| ((paper - v(*d)) / (paper - core)).clamp(0.0, 1.0)).sum::<f32>() - 1.0;
                n += 1.0;
            }
        }
        let more = if n > 0.0 { sum / n } else { 0.0 };
        match side {
            0 => b.y1 as f32 + more,
            1 => b.y0 as f32 - more,
            2 => b.x0 as f32 - more,
            _ => b.x1 as f32 + more,
        }
    };
    // Une page à l'envers ou sur le côté a sa ligne de base en haut, à gauche ou à droite.
    let sides: [(bool, Vec<(f32, f32)>); 4] = [
        (false, letters.iter().map(|b| (mid(b.x0, b.x1), limit(b, 0))).collect()),
        (false, letters.iter().map(|b| (mid(b.x0, b.x1), limit(b, 1))).collect()),
        (true, letters.iter().map(|b| (-mid(b.y0, b.y1), limit(b, 2))).collect()),
        (true, letters.iter().map(|b| (-mid(b.y0, b.y1), limit(b, 3))).collect()),
    ];
    let mut best: Option<(f32, Skew)> = None;
    let keep = |best: &mut Option<(f32, Skew)>, points: &[(f32, f32)], sideways: bool, floor: f32| {
        if let Some((angle, trust)) = aligned(points)
            && trust >= floor
            && best.is_none_or(|(t, _)| trust > t)
        {
            *best = Some((trust, Skew { angle, sideways }));
        }
    };
    if letters.len() >= 12 {
        // Une seule ligne : l'alignement doit être plus net.
        let floor = if letters.len() < 25 { 1.7 } else { 1.25 };
        for (sideways, points) in &sides {
            keep(&mut best, points, *sideways, floor);
        }
    }
    if best.is_none() {
        // Peu de texte : longs traits (tableau, formulaire, dessin), par leur bord.
        let long = |b: &Blob| inside(b) && ((b.x1 - b.x0) * 6 > w || (b.y1 - b.y0) * 6 > h);
        let (all, runs) = blobs(w, h, |i| mask[i]);
        let (mut flat, mut upright) = (Vec::new(), Vec::new());
        for r in runs.iter().filter(|r| r.y > 0 && long(&all[r.blob])) {
            if !mask[r.y * w + r.x0 - 1] {
                upright.push((-(r.y as f32), r.x0 as f32));
            }
            flat.extend((r.x0..r.x1).step_by(3).filter(|x| !mask[(r.y - 1) * w + x]).map(|x| (x as f32, r.y as f32)));
        }
        for points in [flat, upright] {
            if points.len() >= 100 {
                keep(&mut best, &points, false, 2.0);
            }
        }
    }
    best.map(|(_, s)| s)
}

/* ---------------------------------------------------------------- papier */

/// Couleur du papier, relevée par carreaux et prolongée sous l'encre et les images.
pub(crate) struct Paper {
    side: usize,
    cols: usize,
    rows: usize,
    color: Vec<[f32; 3]>,
    /// Part de papier nu : 1 sur le papier, 0 sur une image ou un aplat.
    bare: Vec<f32>,
}

impl Paper {
    /// None : pas de papier reconnaissable (photo pleine page, couverture foncée…).
    pub fn read(p: &Pixels, dpi: f32) -> Option<Paper> {
        let side = ((dpi * 0.1) as usize).max(8);
        let (cols, rows) = (p.w.div_ceil(side), p.h.div_ceil(side));
        let step = (side / 16).max(1);
        let mut color = vec![[0f32; 3]; cols * rows];
        let mut flat = vec![false; cols * rows];
        // Près des bords de la feuille, l'ombre de la reliure change plus vite que celle de la page.
        let margin = |i: usize| {
            let (x, y) = (i % cols, i / cols);
            x.min(cols - 1 - x) * 100 < cols * 7 || y.min(rows - 1 - y) * 100 < rows * 7
        };
        for (n, (c, f)) in color.iter_mut().zip(&mut flat).enumerate() {
            let (bx, by) = (n % cols * side, n / cols * side);
            let at = |x: usize, y: usize| {
                let i = (y * p.w + x) * p.depth;
                &p.data[i..i + p.depth]
            };
            let spots = || (by..(by + side).min(p.h)).step_by(step).flat_map(move |y| (bx..(bx + side).min(p.w)).step_by(step).map(move |x| (x, y)));
            let mut seen = [0u32; 256];
            spots().for_each(|(x, y)| seen[light(at(x, y)) as usize] += 1);
            let total: u32 = seen.iter().sum();
            // Clarté la plus répandue : le papier, même sous un texte serré. À cheval sur une case de
            // couleur, c'est l'un ou l'autre, jamais un mélange.
            let around = |v: usize| seen[v.saturating_sub(5)..(v + 6).min(256)].iter().sum::<u32>();
            let top = (0..256usize).max_by_key(|v| (around(*v), *v)).unwrap_or(255) as u8;
            let spread = if margin(n) { 24 } else { 10 };
            let near = |v: u8| v.abs_diff(top) <= spread;
            let (mut sum, mut n) = ([0f32; 3], 0f32);
            for (x, y) in spots() {
                let q = at(x, y);
                if near(light(q)) {
                    for (k, s) in sum.iter_mut().enumerate() {
                        *s += q[k.min(p.depth - 1)] as f32;
                    }
                    n += 1.0;
                }
            }
            *c = sum.map(|s| s / n.max(1.0));
            let c = *c;
            let pure = spots().filter(|(x, y)| {
                let q = at(*x, *y);
                (0..p.depth).all(|k| (q[k] as f32 - c[k]).abs() <= spread as f32 + 6.0)
            });
            *f = top >= 60 && pure.count() as f32 >= total as f32 * 0.35;
        }
        let level = |c: &[f32; 3]| (c[0] * 77.0 + c[1] * 150.0 + c[2] * 29.0) / 256.0;
        let alike = |a: &[f32; 3], b: &[f32; 3], gap: f32| {
            let (la, lb) = (level(a), level(b));
            (la - lb).abs() <= gap * la.max(lb) && (0..3).all(|k| (a[k] / la - b[k] / lb).abs() <= 0.06)
        };
        // Le papier : la plus grande étendue où la couleur change doucement (une ombre), sans saut.
        let mut zone = vec![usize::MAX; cols * rows];
        let mut sizes = Vec::new();
        for start in 0..zone.len() {
            if !flat[start] || zone[start] != usize::MAX {
                continue;
            }
            let id = sizes.len();
            zone[start] = id;
            let mut todo = vec![start];
            let mut size = 0;
            while let Some(i) = todo.pop() {
                size += 1;
                let (x, y) = (i % cols, i / cols);
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < cols && ny < rows {
                        let j = ny * cols + nx;
                        if flat[j] && zone[j] == usize::MAX && alike(&color[i], &color[j], if margin(i) && margin(j) { 0.18 } else { 0.06 }) {
                            zone[j] = id;
                            todo.push(j);
                        }
                    }
                }
            }
            sizes.push(size);
        }
        let main = (0..sizes.len()).max_by_key(|i| sizes[*i])?;
        if sizes[main] * 100 < zone.len() * 15 {
            return None;
        }
        let mean = |id: usize| {
            let mut m = [0f32; 3];
            zone.iter().zip(&color).filter(|(z, _)| **z == id).for_each(|(_, c)| (0..3).for_each(|k| m[k] += c[k]));
            m.map(|v| v / sizes[id] as f32)
        };
        let paper = mean(main);
        let (low, high) = (paper.iter().copied().fold(f32::MAX, f32::min), paper.iter().copied().fold(0f32, f32::max));
        // Papier foncé ou franchement coloré : c'est voulu. Un papier jaunit, il ne bleuit pas.
        let tint = if paper[2] > paper[0] { 0.12 } else { 0.4 };
        // Peu d'aplats : la page est une photo.
        if level(&paper) < 110.0 || high - low > high * tint || flat.iter().filter(|f| **f).count() * 2 < flat.len() {
            return None;
        }
        let mut bare: Vec<bool> = zone.iter().map(|z| *z == main).collect();
        let mut out = Paper { side, cols, rows, color: color.clone(), bare: Vec::new() };
        out.spread(&bare);
        // Papier isolé par un trait ou une image : de la couleur qu'il aurait à cet endroit.
        let mut gap = vec![(0f32, 0f32); sizes.len()];
        for (i, z) in zone.iter().enumerate().filter(|(_, z)| **z != usize::MAX) {
            let (a, b) = (&color[i], &out.color[i]);
            gap[*z].0 += (level(a) - level(b)) / level(b);
            gap[*z].1 += (0..3).map(|k| (a[k] / level(a) - b[k] / level(b)).abs()).fold(0f32, f32::max);
        }
        for (b, z) in bare.iter_mut().zip(&zone).filter(|(_, z)| **z != usize::MAX) {
            let n = sizes[*z] as f32;
            *b |= (gap[*z].0 / n).abs() < 0.04 && gap[*z].1 / n < 0.03;
        }
        // Une case pâle a pu être gagnée de proche en proche, par ses bords flous : le papier n'est nulle
        // part nettement plus sombre, ou d'une autre teinte, que le plus clair des environs.
        let reach = (dpi * 1.25) as usize / side;
        let doubtful: Vec<usize> = (0..bare.len())
            .filter(|i| bare[*i])
            .filter(|i| {
                let (x, y) = (i % cols, i / cols);
                let mut near: Vec<(f32, usize)> = (y.saturating_sub(reach)..(y + reach + 1).min(rows))
                    .flat_map(|v| (x.saturating_sub(reach)..(x + reach + 1).min(cols)).map(move |u| v * cols + u))
                    .filter(|j| bare[*j])
                    .map(|j| (level(&color[j]), j))
                    .collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (top, j) = near[near.len() * 4 / 5];
                let (a, l, b) = (&color[*i], level(&color[*i]), &color[j]);
                let border = (x.min(cols - 1 - x) * 100 / cols).min(y.min(rows - 1 - y) * 100 / rows);
                let (dim, tint) = match border {
                    0..7 => (0.3, 0.1),
                    7..12 => (0.1, 0.035),
                    _ => (0.05, 0.035),
                };
                l < top * (1.0 - dim) || (0..3).any(|k| (a[k] / l - b[k] / top).abs() > tint)
            })
            .collect();
        doubtful.into_iter().for_each(|i| bare[i] = false);
        out.color = color;
        out.spread(&bare);
        out.bare = bare.iter().map(|b| *b as u8 as f32).collect();
        out.soften();
        Some(out)
    }

    fn around(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let (cols, rows, x, y) = (self.cols, self.rows, i % self.cols, i / self.cols);
        (y.saturating_sub(1)..(y + 2).min(rows)).flat_map(move |v| (x.saturating_sub(1)..(x + 2).min(cols)).map(move |u| v * cols + u)).filter(move |j| *j != i)
    }

    fn mean(&self, of: impl Iterator<Item = usize>) -> Option<[f32; 3]> {
        let (mut m, mut n) = ([0f32; 3], 0f32);
        for j in of {
            (0..3).for_each(|k| m[k] += self.color[j][k]);
            n += 1.0;
        }
        (n > 0.0).then(|| m.map(|v| v / n))
    }

    /// Prolonge la couleur du papier là où il est caché.
    fn spread(&mut self, bare: &[bool]) {
        let mut known = bare.to_vec();
        let mut edge: Vec<usize> = (0..known.len()).filter(|i| known[*i]).collect();
        while !edge.is_empty() {
            let mut next: Vec<usize> = edge.iter().flat_map(|i| self.around(*i)).filter(|j| !known[*j]).collect();
            next.sort_unstable();
            next.dedup();
            let colors: Vec<_> = next.iter().filter_map(|j| self.mean(self.around(*j).filter(|k| known[*k]))).collect();
            for (j, c) in next.iter().zip(colors) {
                self.color[*j] = c;
                known[*j] = true;
            }
            edge = next;
        }
        for _ in 0..24 {
            for i in (0..bare.len()).filter(|i| !bare[*i]) {
                self.color[i] = self.mean(self.around(i)).unwrap_or(self.color[i]);
            }
        }
    }

    /// Lisse les carreaux entre eux : pas de raccord visible.
    fn soften(&mut self) {
        let color = (0..self.color.len()).map(|i| self.mean(self.around(i).chain([i])).unwrap_or(self.color[i])).collect();
        let bare = (0..self.bare.len()).map(|i| {
            let v: Vec<f32> = self.around(i).chain([i]).map(|j| self.bare[j]).collect();
            v.iter().sum::<f32>() / v.len() as f32
        });
        self.bare = bare.collect();
        self.color = color;
    }

    /// Couleur du papier et part de papier nu à cet endroit.
    pub fn at(&self, x: usize, y: usize) -> ([f32; 3], f32) {
        let place = |v: usize, n: usize| {
            let t = ((v as f32 + 0.5) / self.side as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (t as usize, (t as usize + 1).min(n - 1), t.fract())
        };
        let ((x0, x1, u), (y0, y1, v)) = (place(x, self.cols), place(y, self.rows));
        let (mut c, mut bare) = ([0f32; 3], 0f32);
        for (i, t) in [(y0 * self.cols + x0, (1.0 - u) * (1.0 - v)), (y0 * self.cols + x1, u * (1.0 - v)), (y1 * self.cols + x0, (1.0 - u) * v), (y1 * self.cols + x1, u * v)] {
            (0..3).for_each(|k| c[k] += self.color[i][k] * t);
            bare += self.bare[i] * t;
        }
        (c, bare)
    }

    /// Déjà blanc et régulier, à quelques carreaux près (au bord d'une photo ou d'une case) ?
    fn is_white(&self) -> bool {
        let bare: Vec<_> = self.color.iter().zip(&self.bare).filter(|(_, b)| **b > 0.5).collect();
        bare.iter().filter(|(c, _)| c.iter().any(|v| *v < 250.0)).count() * 50 <= bare.len()
    }
}

/// Papier rendu blanc, ombres retirées, encre renforcée. Faux : il l'était déjà.
pub(crate) fn whiten(p: &mut Pixels, paper: &Paper) -> bool {
    if paper.is_white() {
        return false;
    }
    // Encre : un gris délavé devient plus sombre, sur le papier seulement (pas dans les photos).
    let mut seen = [0u32; 256];
    let mut tint = [[0f32; 3]; 256];
    let step = 1 + p.w * p.h / 2_000_000;
    for i in (0..p.w * p.h).step_by(step) {
        let (c, bare) = paper.at(i % p.w, i / p.w);
        if bare > 0.5 {
            let v = light(&p.data[i * p.depth..(i + 1) * p.depth]) as f32 / light(&c.map(|v| v as u8)).max(1) as f32;
            if v < 0.6 {
                let v = (v * 255.0) as usize;
                seen[v] += 1;
                (0..3).for_each(|k| tint[v][k] += p.data[i * p.depth + k.min(p.depth - 1)] as f32 * 255.0 / c[k].max(1.0));
            }
        }
    }
    let total: u32 = seen.iter().sum();
    let mut left = total / 4;
    let black = seen.iter().position(|n| {
        let found = *n > left;
        left = left.saturating_sub(*n);
        found
    });
    // Même teinte pour l'encre et le papier : sur un papier jauni, le noir ne vire pas au bleu.
    let level = black.unwrap_or(0);
    let low = tint[level].iter().copied().fold(f32::MAX, f32::min) / seen[level].max(1) as f32;
    let black = tint[level].map(|v| (v / seen[level].max(1) as f32).min(low + 40.0).min(100.0) * 0.85);
    let (w, d) = (p.w, p.depth);
    each_row(&mut p.data, w * d, |y, row| {
        for (x, q) in row.chunks_exact_mut(d).enumerate() {
            let (c, bare) = paper.at(x, y);
            let mut v = [0f32; 3];
            for k in 0..d {
                let lit = (q[k] as f32 * 255.0 / c[k].max(1.0)).min(255.0);
                let deep = ((lit - black[k]) * 255.0 / (255.0 - black[k])).max(0.0);
                v[k] = lit + (deep - lit) * bare;
            }
            // Grain du papier : tout ce qui est presque blanc le devient, sans saut. Une couleur pâle
            // (fond de case, surlignage, ciel d'une photo) reste.
            let l = v[..d].iter().copied().fold(255.0, f32::min);
            let t = ((l - 236.0 + 34.0 * bare) / (18.0 + 14.0 * bare)).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            for k in 0..d {
                q[k] = (v[k] + (255.0 - v[k]) * t).round() as u8;
            }
        }
    });
    true
}

/* ---------------------------------------------------------------- poussières et bords */

/// Ce que [`clean`] a effacé.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Cleaned {
    pub specks: usize,
    pub edges: usize,
}

/// Efface les points de poussière isolés et les bords noirs du scanner. `paper` : None pour une image
/// en noir et blanc ; `whitened` : le papier vient d'être blanchi.
pub(crate) fn clean(p: &mut Pixels, paper: Option<&Paper>, whitened: bool, dpi: f32) -> Cleaned {
    let (w, h) = (p.w, p.h);
    let g = p.gray();
    let sheet = paper;
    let paper = paper.filter(|_| !whitened);
    let level = |i: usize| paper.map_or(255.0, |s| light(&s.at(i % w, i / w).0.map(|v| v as u8)) as f32);
    let dark: Vec<bool> = match paper {
        None => g.iter().map(|v| *v < 150).collect(),
        Some(_) => g.iter().enumerate().map(|(i, v)| (*v as f32) < level(i) * 0.6).collect(),
    };
    let (blobs, runs) = blobs(w, h, |i| dark[i]);
    let mut gone = vec![false; w * h];
    let edges = edges(&blobs, &runs, (w, h), dpi, &g, &mut gone);
    let specks = specks(&blobs, &runs, (w, h), dpi, &|b| sheet.is_none_or(|s| s.at((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2).1 > 0.95), &mut gone);
    if edges + specks == 0 {
        return Cleaned::default();
    }
    // Le pourtour estompé part avec la tache, de proche en proche, sans aller loin.
    let mut edge: Vec<usize> = (0..gone.len()).filter(|i| gone[*i]).collect();
    for _ in 0..((dpi / 72.0).round() as usize).max(1) {
        let mut next = Vec::new();
        for i in edge {
            let (x, y) = (i % w, i / w);
            for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                if nx < w && ny < h {
                    let j = ny * w + nx;
                    if !gone[j] && !dark[j] && (g[j] as f32) < level(j) * 0.96 {
                        gone[j] = true;
                        next.push(j);
                    }
                }
            }
        }
        edge = next;
    }
    for i in (0..gone.len()).filter(|i| gone[*i]) {
        p.paint(i, paper.map_or([255.0; 3], |s| s.at(i % w, i / w).0));
    }
    Cleaned { specks, edges }
}

/// Points isolés : bien plus petits qu'un point de ponctuation, ou de cette taille mais loin de tout ;
/// seulement sur le papier (`bare`), pas dans une photo.
fn specks(blobs: &[Blob], runs: &[Run], (w, h): (usize, usize), dpi: f32, bare: &dyn Fn(&Blob) -> bool, gone: &mut [bool]) -> usize {
    let pt = dpi / 72.0;
    let (tiny, small) = ((0.6 * pt).max(1.0), 2.0 * pt);
    let cell = pt.ceil().max(2.0) as usize;
    let (cols, rows) = (w / cell + 1, h / cell + 1);
    // Encre de plus que des poussières, et nombre de poussières, par case ; puis sommes cumulées.
    let mut solid = vec![0u32; (cols + 1) * (rows + 1)];
    let mut dust = solid.clone();
    let at = |x: usize, y: usize| (y / cell + 1) * (cols + 1) + x / cell + 1;
    for r in runs.iter().filter(|r| blobs[r.blob].side() as f32 > tiny) {
        for x in (r.x0..r.x1).step_by(cell).chain([r.x1 - 1]) {
            solid[at(x, r.y)] += 1;
        }
    }
    let own = |b: &Blob| -> u32 { ((b.x1 - b.x0).div_ceil(cell) as u32 + 1) * (b.y1 - b.y0) as u32 };
    for b in blobs.iter().filter(|b| b.side() as f32 <= tiny) {
        dust[at(b.x0, b.y0)] += 1;
    }
    for v in [&mut solid, &mut dust] {
        for y in 1..=rows {
            let mut line = 0;
            for x in 1..=cols {
                line += v[y * (cols + 1) + x];
                v[y * (cols + 1) + x] = v[(y - 1) * (cols + 1) + x] + line;
            }
        }
    }
    let within = |v: &[u32], b: &Blob, reach: usize| {
        let (x0, y0) = ((b.x0 / cell).saturating_sub(reach), (b.y0 / cell).saturating_sub(reach));
        let (x1, y1) = ((b.x1 / cell + reach + 1).min(cols), (b.y1 / cell + reach + 1).min(rows));
        let s = |x: usize, y: usize| v[y * (cols + 1) + x];
        s(x1, y1) + s(x0, y0) - s(x0, y1) - s(x1, y0)
    };
    let drop: Vec<bool> = blobs
        .iter()
        .map(|b| {
            let side = b.side() as f32;
            let alone = if side <= tiny {
                // Une trame (photo en noir et blanc) est faite de points serrés : gardée.
                within(&solid, b, 1) == 0 && within(&dust, b, 4) < 7
            } else {
                side <= small && within(&solid, b, 9) <= own(b)
            };
            alone && bare(b)
        })
        .collect();
    for r in runs.iter().filter(|r| drop[r.blob]) {
        gone[r.y * w + r.x0..r.y * w + r.x1].fill(true);
    }
    drop.iter().filter(|d| **d).count()
}

/// Pixel situé à une distance et une profondeur données d'un bord de l'image.
type Place<'a> = &'a dyn Fn(usize, usize) -> usize;

/// Bandes noires laissées par le scanner le long des bords : profondes de 12 % au plus, pleines (un
/// bandeau où du texte est écrit en blanc reste).
fn edges(blobs: &[Blob], runs: &[Run], (w, h): (usize, usize), dpi: f32, g: &[u8], gone: &mut [bool]) -> usize {
    let mm = dpi / 25.4;
    let mut found = 0;
    let mut dark = vec![false; w * h];
    for r in runs {
        let b = &blobs[r.blob];
        if b.x0 == 0 || b.y0 == 0 || b.x1 == w || b.y1 == h {
            dark[r.y * w + r.x0..r.y * w + r.x1].fill(true);
        }
    }
    // Chaque bord, lu de l'extérieur vers l'intérieur : (longueur, profondeur, place d'un pixel).
    let sides: [(usize, usize, Place); 4] =
        [(h, w, &|i, d| i * w + d), (h, w, &|i, d| i * w + w - 1 - d), (w, h, &|i, d| d * w + i), (w, h, &|i, d| (h - 1 - d) * w + i)];
    for (len, depth, at) in sides {
        let most = depth * 12 / 100;
        let deep: Vec<usize> = (0..len).map(|i| (0..=most).take_while(|d| *d < depth && dark[at(i, *d)]).count()).collect();
        let mut i = 0;
        while i < len {
            if deep[i] == 0 {
                i += 1;
                continue;
            }
            let from = i;
            while i < len && deep[i] > 0 {
                i += 1;
            }
            let part = from..i;
            // Aux coins, la bande du bord voisin occupe toute la profondeur : elle n'est pas d'ici.
            let corner = |k: usize| k < len * 12 / 100 || k + len * 12 / 100 >= len;
            let shallow: Vec<usize> = part.clone().filter(|k| deep[*k] <= most).collect();
            let crossed = part.clone().filter(|k| deep[*k] > most && !corner(*k)).count();
            if (shallow.len() as f32) < 4.0 * mm || crossed * 5 > part.len() {
                continue;
            }
            // Encre qui reprend derrière un blanc : des lettres claires dans un bandeau, pas une ombre.
            let (mut beyond, mut area, mut sum) = (0usize, 0usize, 0usize);
            for k in &shallow {
                beyond += (deep[*k]..most).filter(|d| dark[at(*k, *d)]).count();
                area += deep[*k];
                sum += (0..deep[*k]).map(|d| g[at(*k, d)] as usize).sum::<usize>();
            }
            if beyond * 8 > area || sum > area * 90 || (area as f32) < shallow.len() as f32 * 0.3 * mm {
                continue;
            }
            // Au coin, la bande garde la profondeur qu'elle a juste avant.
            for k in part {
                let deep = if deep[k] <= most { deep[k] } else { deep[*shallow.iter().min_by_key(|s| s.abs_diff(k)).unwrap_or(&k)] };
                (0..deep.min(most)).for_each(|d| gone[at(k, d)] = true);
            }
            found += 1;
        }
    }
    // Une tache dont l'essentiel resterait n'est pas un bord : bandeau de la page, dessin, cadre.
    let mut taken = vec![0usize; blobs.len()];
    let gone_in = |gone: &[bool], r: &Run| gone[r.y * w + r.x0..r.y * w + r.x1].iter().filter(|g| **g).count();
    runs.iter().for_each(|r| taken[r.blob] += gone_in(gone, r));
    let kept: Vec<bool> = taken.iter().zip(blobs).map(|(n, b)| *n > 0 && n * 10 < b.area * 7).collect();
    for r in runs.iter().filter(|r| kept[r.blob]) {
        gone[r.y * w + r.x0..r.y * w + r.x1].fill(false);
    }
    if taken.iter().zip(&kept).any(|(n, k)| *n > 0 && !k) { found } else { 0 }
}

/// L'image n'a-t-elle que des gris ? Un tampon ou une signature de couleur suffit à dire non.
pub(crate) fn colorless(p: &Pixels) -> bool {
    // Moyennes par petits carrés : les franges de couleur des lettres et le grain s'y effacent.
    const SIDE: usize = 8;
    let tinted = |x: usize, y: usize| {
        let sum = (0..SIDE * SIDE).fold([0u32; 3], |s, i| {
            let at = ((y + i / SIDE) * p.w + x + i % SIDE) * 3;
            [0, 1, 2].map(|k| s[k] + p.data[at + k] as u32)
        });
        let (low, high) = (sum.iter().min().unwrap_or(&0), sum.iter().max().unwrap_or(&0));
        high - low > 12 * (SIDE * SIDE) as u32
    };
    let (cols, rows) = (p.w / SIDE, p.h / SIDE);
    p.depth == 1 || (0..cols * rows).filter(|i| tinted(i % cols * SIDE, i / cols * SIDE)).count() * 5000 < cols * rows
}
