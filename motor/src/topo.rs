//! Topografía de interior: cámaras y galerías.
//!
//! 1. Los trozos leídos (fragmentos) se agrupan en **zonas** de ~500 000 triángulos (partición por la mediana
//!    del lado más largo) y cada zona se cose.
//! 2. En ~6 000 caras de cada zona se mide el **ancho del hueco**: rayos a los dos lados de la cara (un cono de
//!    5 rayos a ±23°); el lado del hueco es el que tiene un número impar de cortes (paridad), si hay pared por
//!    los dos lados. Cada cara toma la medida más cercana por la malla y se suaviza con la mediana de sus vecinas.
//! 3. Límite automático: Otsu sobre log10 de todas las medidas del fichero (las de menos de 2,5 m no cuentan).
//! 4. Cada cara queda como cámara o galería; las islas pequeñas que lindan con la otra clase cambian de clase;
//!    cada parte conexa se reduce entera (sin tocar sus bordes, para que siga cosida) y lleva su ancho mediano.

use crate::motor::{par_map, Pz};
use crate::nucleo;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Un trozo de topografía tal como se ha leído (soldado, sin reducir), en coordenadas reales.
pub struct Frag {
    pub capa: String,
    pub p: Vec<f64>,
    pub f: Vec<i32>,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    /// desvío al que se ha simplificado por dentro para caber en memoria (m)
    pub e0: f64,
}

impl Frag {
    pub fn nuevo(capa: String, p: Vec<f64>, f: Vec<i32>, e0: f64) -> Frag {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for v in p.chunks_exact(3) { for a in 0..3 { lo[a] = lo[a].min(v[a]); hi[a] = hi[a].max(v[a]); } }
        Frag { capa, p, f, lo, hi, e0 }
    }
    pub fn nf(&self) -> usize { self.f.len() / 3 }
    pub fn bytes(&self) -> u64 { (self.p.len() * 8 + self.f.len() * 4 + 96) as u64 }
}

const CARAS_ZONA: usize = 500_000;
const MUESTRAS: usize = 6_000;
const MIN_MEDIDA: f64 = 2.5;
const ISLA: usize = 3_000;
const ANGULO: f64 = 23.0 * std::f64::consts::PI / 180.0;

/* ------------------------------------ BVH y rayos ------------------------------------ */

#[derive(Clone, Copy)]
struct Nodo { lo: [f32; 3], hi: [f32; 3], a: u32, n: u32 }

struct Bvh { nodos: Vec<Nodo>, tri: Vec<u32>, v: Vec<[f32; 9]> }

impl Bvh {
    fn nuevo(p: &[f32], f: &[i32]) -> Bvh {
        let nt = f.len() / 3;
        let v: Vec<[f32; 9]> = (0..nt).map(|t| {
            let mut x = [0f32; 9];
            for k in 0..3 { for a in 0..3 { x[3 * k + a] = p[3 * f[3 * t + k] as usize + a]; } }
            x
        }).collect();
        let cen: Vec<[f32; 3]> = v.iter().map(|x| [(x[0] + x[3] + x[6]) / 3.0, (x[1] + x[4] + x[7]) / 3.0, (x[2] + x[5] + x[8]) / 3.0]).collect();
        let mut tri: Vec<u32> = (0..nt as u32).collect();
        let mut nodos = vec![Nodo { lo: [0.0; 3], hi: [0.0; 3], a: 0, n: 0 }];
        let mut pila = vec![(0usize, 0usize, nt)];
        while let Some((i, a, b)) = pila.pop() {
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            let (mut clo, mut chi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for &t in &tri[a..b] {
                let x = &v[t as usize];
                for k in 0..3 { for e in 0..3 { lo[e] = lo[e].min(x[3 * k + e]); hi[e] = hi[e].max(x[3 * k + e]); } }
                for e in 0..3 { clo[e] = clo[e].min(cen[t as usize][e]); chi[e] = chi[e].max(cen[t as usize][e]); }
            }
            nodos[i].lo = lo;
            nodos[i].hi = hi;
            if b - a <= 4 { nodos[i].a = a as u32; nodos[i].n = (b - a) as u32; continue; }
            let eje = (0..3).max_by(|&x, &y| (chi[x] - clo[x]).partial_cmp(&(chi[y] - clo[y])).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
            let m = (a + b) / 2;
            tri[a..b].select_nth_unstable_by(m - a, |&x, &y| cen[x as usize][eje].partial_cmp(&cen[y as usize][eje]).unwrap_or(std::cmp::Ordering::Equal));
            let iz = nodos.len();
            nodos.push(Nodo { lo: [0.0; 3], hi: [0.0; 3], a: 0, n: 0 });
            nodos.push(Nodo { lo: [0.0; 3], hi: [0.0; 3], a: 0, n: 0 });
            nodos[i].a = iz as u32;
            pila.push((iz, a, m));
            pila.push((iz + 1, m, b));
        }
        Bvh { nodos, tri, v }
    }

    /// distancia al primer corte (sin contar la cara `fuera`) y número total de cortes a lo largo del rayo
    fn rayo(&self, o: [f32; 3], d: [f32; 3], fuera: u32) -> (f32, u32) {
        let inv = [1.0 / d[0], 1.0 / d[1], 1.0 / d[2]];
        let (mut mejor, mut cortes) = (f32::INFINITY, 0u32);
        let mut pila = [0u32; 128];
        let mut np = 1;
        while np > 0 {
            np -= 1;
            let nd = self.nodos[pila[np] as usize];
            let (mut t0, mut t1) = (0f32, f32::INFINITY);
            let mut fuera_caja = false;
            for e in 0..3 {
                let (a, b) = ((nd.lo[e] - o[e]) * inv[e], (nd.hi[e] - o[e]) * inv[e]);
                let (a, b) = if a < b { (a, b) } else { (b, a) };
                t0 = t0.max(a);
                t1 = t1.min(b);
                if t0 > t1 || a.is_nan() { fuera_caja = true; break; }
            }
            if fuera_caja { continue; }
            if nd.n > 0 {
                for &t in &self.tri[nd.a as usize..(nd.a + nd.n) as usize] {
                    if t == fuera { continue; }
                    if let Some(x) = corte(o, d, &self.v[t as usize]) { cortes += 1; if x < mejor { mejor = x; } }
                }
            } else if np + 2 <= pila.len() {
                pila[np] = nd.a;
                pila[np + 1] = nd.a + 1;
                np += 2;
            }
        }
        (mejor, cortes)
    }
}

/// Möller–Trumbore
#[inline]
fn corte(o: [f32; 3], d: [f32; 3], v: &[f32; 9]) -> Option<f32> {
    let e1 = [v[3] - v[0], v[4] - v[1], v[5] - v[2]];
    let e2 = [v[6] - v[0], v[7] - v[1], v[8] - v[2]];
    let p = [d[1] * e2[2] - d[2] * e2[1], d[2] * e2[0] - d[0] * e2[2], d[0] * e2[1] - d[1] * e2[0]];
    let det = e1[0] * p[0] + e1[1] * p[1] + e1[2] * p[2];
    if det.abs() < 1e-12 { return None; }
    let id = 1.0 / det;
    let s = [o[0] - v[0], o[1] - v[1], o[2] - v[2]];
    let u = (s[0] * p[0] + s[1] * p[1] + s[2] * p[2]) * id;
    if !(0.0..=1.0).contains(&u) { return None; }
    let q = [s[1] * e1[2] - s[2] * e1[1], s[2] * e1[0] - s[0] * e1[2], s[0] * e1[1] - s[1] * e1[0]];
    let w = (d[0] * q[0] + d[1] * q[1] + d[2] * q[2]) * id;
    if w < 0.0 || u + w > 1.0 { return None; }
    let t = (e2[0] * q[0] + e2[1] * q[1] + e2[2] * q[2]) * id;
    if t > 1e-4 { Some(t) } else { None }
}

/* ------------------------------------ zonas ------------------------------------ */

/// Partición recursiva de los fragmentos por la mediana del lado más largo (centros pesados por caras).
fn particiona(fr: &[Frag], idx: Vec<usize>, out: &mut Vec<Vec<usize>>) {
    let total: usize = idx.iter().map(|&i| fr[i].nf()).sum();
    if total <= CARAS_ZONA || idx.len() <= 1 { out.push(idx); return; }
    let cen = |i: usize, a: usize| (fr[i].lo[a] + fr[i].hi[a]) / 2.0;
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for &i in &idx { for a in 0..3 { lo[a] = lo[a].min(cen(i, a)); hi[a] = hi[a].max(cen(i, a)); } }
    let eje = (0..3).max_by(|&x, &y| (hi[x] - lo[x]).partial_cmp(&(hi[y] - lo[y])).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
    let mut v = idx;
    v.sort_by(|&x, &y| cen(x, eje).partial_cmp(&cen(y, eje)).unwrap_or(std::cmp::Ordering::Equal));
    let mut acc = 0;
    let mut k = 0;
    while k < v.len() - 1 && acc + fr[v[k]].nf() <= total / 2 { acc += fr[v[k]].nf(); k += 1; }
    let k = k.max(1);
    let b = v.split_off(k);
    particiona(fr, v, out);
    particiona(fr, b, out);
}

/// Una zona cosida con el ancho de cada cara.
struct Zona { capa: String, p: Vec<f64>, f: Vec<i32>, ancho: Vec<f32>, medidas: Vec<f32>, e0: f64 }

/// vecinas de cada cara por sus aristas (-1 si no hay)
fn vecinas(f: &[i32]) -> Vec<[i32; 3]> {
    let nt = f.len() / 3;
    let mut ar: HashMap<(i32, i32), i32> = HashMap::with_capacity(nt * 2);
    let mut v = vec![[-1i32; 3]; nt];
    for t in 0..nt {
        for e in 0..3 {
            let (a, b) = (f[3 * t + e], f[3 * t + (e + 1) % 3]);
            let k = if a < b { (a, b) } else { (b, a) };
            match ar.get(&k) {
                Some(&u) => {
                    let u = u as usize;
                    v[t][e] = u as i32;
                    for e2 in 0..3 { let (x, y) = (f[3 * u + e2], f[3 * u + (e2 + 1) % 3]); if (x.min(y), x.max(y)) == k && v[u][e2] < 0 { v[u][e2] = t as i32; break; } }
                }
                None => { ar.insert(k, t as i32); }
            }
        }
    }
    v
}

fn mide(fr: &[Frag], idx: &[usize], tol: f64) -> Zona {
    let mut p = Vec::new();
    let mut f = Vec::new();
    let mut e0 = 0f64;
    for &i in idx {
        let b = (p.len() / 3) as i32;
        p.extend_from_slice(&fr[i].p);
        f.extend(fr[i].f.iter().map(|&x| x + b));
        e0 = e0.max(fr[i].e0);
    }
    let capa = idx.first().map(|&i| fr[i].capa.clone()).unwrap_or_default();
    let m = nucleo::soldar(&p, &f, tol);
    drop(p);
    let nt = m.f.len() / 3;
    if nt == 0 { return Zona { capa, p: m.p, f: m.f, ancho: Vec::new(), medidas: Vec::new(), e0 }; }
    // coordenadas f32 relativas al centro de la zona para los rayos
    let mut c = [0f64; 3];
    for v in m.p.chunks_exact(3) { for a in 0..3 { c[a] += v[a]; } }
    let nv = (m.p.len() / 3).max(1) as f64;
    for a in 0..3 { c[a] /= nv; }
    let p32: Vec<f32> = m.p.chunks_exact(3).flat_map(|v| [(v[0] - c[0]) as f32, (v[1] - c[1]) as f32, (v[2] - c[2]) as f32]).collect();
    let bvh = Bvh::nuevo(&p32, &m.f);
    let paso = (nt / MUESTRAS).max(1);
    let mut medida = vec![f32::NAN; nt];
    let mut medidas = Vec::new();
    let (ca, sa) = (ANGULO.cos() as f32, ANGULO.sin() as f32);
    for t in (0..nt).step_by(paso) {
        let x = &bvh.v[t];
        let e1 = [x[3] - x[0], x[4] - x[1], x[5] - x[2]];
        let e2 = [x[6] - x[0], x[7] - x[1], x[8] - x[2]];
        let mut n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l < 1e-9 { continue; }
        for a in 0..3 { n[a] /= l; }
        // base tangente
        let r = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let mut u = [n[1] * r[2] - n[2] * r[1], n[2] * r[0] - n[0] * r[2], n[0] * r[1] - n[1] * r[0]];
        let lu = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
        for a in 0..3 { u[a] /= lu; }
        let w = [n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0]];
        let cen = [(x[0] + x[3] + x[6]) / 3.0, (x[1] + x[4] + x[7]) / 3.0, (x[2] + x[5] + x[8]) / 3.0];
        let mut lado = [(f32::INFINITY, 0u32); 2];
        for (k, s) in [1f32, -1.0].into_iter().enumerate() {
            let o = [cen[0] + s * n[0] * 0.005, cen[1] + s * n[1] * 0.005, cen[2] + s * n[2] * 0.005];
            let (d0, cortes) = bvh.rayo(o, [s * n[0], s * n[1], s * n[2]], t as u32);
            let mut dmin = d0;
            for g in [u, [-u[0], -u[1], -u[2]], w, [-w[0], -w[1], -w[2]]] {
                let d = [s * n[0] * ca + g[0] * sa, s * n[1] * ca + g[1] * sa, s * n[2] * ca + g[2] * sa];
                let (di, _) = bvh.rayo(o, d, t as u32);
                if di.is_finite() { dmin = dmin.min(di * ca); }
            }
            lado[k] = (dmin, cortes);
        }
        let (a, b) = (lado[0], lado[1]);
        let v = match (a.0.is_finite(), b.0.is_finite()) {
            (true, false) => a.0,
            (false, true) => b.0,
            (true, true) => {
                // la paridad solo se usa si hay pared por los dos lados
                match (a.1 % 2 == 1, b.1 % 2 == 1) { (true, false) => a.0, (false, true) => b.0, _ => a.0.min(b.0) }
            }
            _ => continue,
        };
        if v > 0.0 && v < 500.0 { medida[t] = v; medidas.push(v); }
    }
    // cada cara toma la medida más cercana por la malla (BFS) y se suaviza con la mediana de sus vecinas
    let vec = vecinas(&m.f);
    let mut cola: VecDeque<usize> = (0..nt).filter(|&t| medida[t].is_finite()).collect();
    let mut ancho = medida;
    while let Some(t) = cola.pop_front() {
        for &u in &vec[t] {
            if u >= 0 && !ancho[u as usize].is_finite() { ancho[u as usize] = ancho[t]; cola.push_back(u as usize); }
        }
    }
    for _ in 0..2 {
        let prev = ancho.clone();
        for t in 0..nt {
            let mut v: Vec<f32> = std::iter::once(prev[t]).chain(vec[t].iter().filter(|&&u| u >= 0).map(|&u| prev[u as usize])).filter(|x| x.is_finite()).collect();
            if v.is_empty() { continue; }
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            ancho[t] = v[v.len() / 2];
        }
    }
    Zona { capa, p: m.p, f: m.f, ancho, medidas, e0 }
}

/// Clasifica las caras de una zona, cambia las islas pequeñas y reduce cada parte conexa.
fn reduce_zona(z: Zona, corte: f64, tol: f64, controla: bool) -> Vec<Pz> {
    let nt = z.f.len() / 3;
    if nt == 0 { return Vec::new(); }
    let vec = vecinas(&z.f);
    let mut cam: Vec<bool> = z.ancho.iter().map(|&w| corte > 0.0 && w.is_finite() && w as f64 > corte).collect();
    // componentes de la misma clase
    let componentes = |cam: &[bool]| -> (Vec<u32>, Vec<usize>) {
        let mut comp = vec![u32::MAX; nt];
        let mut tam = Vec::new();
        for s in 0..nt {
            if comp[s] != u32::MAX { continue; }
            let id = tam.len() as u32;
            let mut pila = vec![s];
            comp[s] = id;
            let mut n = 0;
            while let Some(t) = pila.pop() {
                n += 1;
                for &u in &vec[t] { if u >= 0 && comp[u as usize] == u32::MAX && cam[u as usize] == cam[t] { comp[u as usize] = id; pila.push(u as usize); } }
            }
            tam.push(n);
        }
        (comp, tam)
    };
    if corte > 0.0 {
        let (comp, tam) = componentes(&cam);
        let mut cambia = vec![false; tam.len()];
        for t in 0..nt {
            let c = comp[t] as usize;
            if tam[c] < ISLA && vec[t].iter().any(|&u| u >= 0 && cam[u as usize] != cam[t]) { cambia[c] = true; }
        }
        for t in 0..nt { if cambia[comp[t] as usize] { cam[t] = !cam[t]; } }
    }
    let (comp, tam) = componentes(&cam);
    let mut caras: Vec<Vec<i32>> = tam.iter().map(|&n| Vec::with_capacity(n * 3)).collect();
    let mut anchos: Vec<Vec<f32>> = vec![Vec::new(); tam.len()];
    for t in 0..nt {
        let c = comp[t] as usize;
        caras[c].extend_from_slice(&z.f[3 * t..3 * t + 3]);
        if z.ancho[t].is_finite() { anchos[c].push(z.ancho[t]); }
    }
    let mut out = Vec::new();
    for (c, f) in caras.into_iter().enumerate() {
        let sub = nucleo::compactar(&z.p, &f);
        let mut a = std::mem::take(&mut anchos[c]);
        a.sort_by(|x, y| x.partial_cmp(y).unwrap());
        let ancho = if a.is_empty() { f64::NAN } else { a[a.len() / 2] as f64 };
        if let Some(g) = nucleo::prepara_con(&sub.p, &sub.f, tol, crate::motor::MAX_TOPO, true, true, controla) {
            out.push(Pz::topo(z.capa.clone(), g, ancho, corte, z.e0));
        }
    }
    out
}

/// Fragmentos → piezas reducidas por partes. `prog(fase, fracción)`.
pub fn zonas(fr: Vec<Frag>, tol: f64, hilos: usize, controla: bool, prog: &(dyn Fn(&str, f64) + Sync)) -> (Vec<Pz>, f64) {
    let mut grupos = Vec::new();
    particiona(&fr, (0..fr.len()).collect(), &mut grupos);
    let hechas = AtomicUsize::new(0);
    let n = grupos.len().max(1);
    prog("uniendo zonas", 0.0);
    let t0 = std::time::Instant::now();
    let zonas: Vec<Zona> = par_map(&grupos, hilos, |g| {
        let z = mide(&fr, g, tol);
        prog("uniendo zonas", (hechas.fetch_add(1, Ordering::Relaxed) + 1) as f64 / n as f64);
        z
    });
    drop(fr);
    let todas: Vec<(f64, f64)> = zonas.iter().flat_map(|z| z.medidas.iter().filter(|&&w| w as f64 >= MIN_MEDIDA).map(|&w| ((w as f64).log10(), 1.0))).collect();
    let corte = if todas.len() >= 20 { nucleo::corte_otsu(todas) } else { 0.0 };
    if std::env::var("RED_TIEMPOS").is_ok() { eprintln!("medir: {:?}", t0.elapsed()); }
    let hechas = AtomicUsize::new(0);
    prog("reduciendo zonas", 0.0);
    let zonas: Vec<std::sync::Mutex<Option<Zona>>> = zonas.into_iter().map(|z| std::sync::Mutex::new(Some(z))).collect();
    let piezas: Vec<Vec<Pz>> = par_map(&zonas, hilos, |z| {
        let z = z.lock().unwrap().take().unwrap();
        let r = reduce_zona(z, corte, tol, controla);
        prog("reduciendo zonas", (hechas.fetch_add(1, Ordering::Relaxed) + 1) as f64 / n as f64);
        r
    });
    (piezas.into_iter().flatten().collect(), corte)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// caja hueca (normales hacia fuera) de lados a, b, c
    fn caja(o: [f64; 3], s: [f64; 3], n: usize) -> (Vec<f64>, Vec<i32>) {
        let mut p = Vec::new();
        let mut f = Vec::new();
        for eje in 0..3 {
            for lado in [0.0, 1.0] {
                let (u, v) = ((eje + 1) % 3, (eje + 2) % 3);
                let b = (p.len() / 3) as i32;
                for i in 0..=n {
                    for j in 0..=n {
                        let mut q = [0.0; 3];
                        q[eje] = o[eje] + lado * s[eje];
                        q[u] = o[u] + s[u] * i as f64 / n as f64;
                        q[v] = o[v] + s[v] * j as f64 / n as f64;
                        p.extend_from_slice(&q);
                    }
                }
                for i in 0..n as i32 {
                    for j in 0..n as i32 {
                        let k = |a: i32, c: i32| b + a * (n as i32 + 1) + c;
                        if lado == 0.0 { f.extend_from_slice(&[k(i, j), k(i, j + 1), k(i + 1, j + 1), k(i, j), k(i + 1, j + 1), k(i + 1, j)]); }
                        else { f.extend_from_slice(&[k(i, j), k(i + 1, j + 1), k(i, j + 1), k(i, j), k(i + 1, j), k(i + 1, j + 1)]); }
                    }
                }
            }
        }
        (p, f)
    }

    #[test]
    fn galeria_y_camara() {
        // galería de 5 m de ancho y cámara de 15 x 30 x 25 m, separadas
        let (pg, fg) = caja([0.0, 0.0, 0.0], [5.0, 200.0, 5.0], 30);
        let (pc, fc) = caja([100.0, 0.0, 0.0], [15.0, 30.0, 25.0], 30);
        let fr = vec![Frag::nuevo("T".into(), pg, fg, 0.0), Frag::nuevo("T".into(), pc, fc, 0.0)];
        let (piezas, corte) = zonas(fr, 0.01, 2, true, &|_, _| {});
        assert!(corte > 5.0 && corte < 15.0, "corte {corte}");
        let gal = piezas.iter().filter(|p| p.ancho < corte).count();
        let cam = piezas.iter().filter(|p| p.ancho > corte).count();
        assert!(gal >= 1 && cam >= 1, "galerías {gal} cámaras {cam}");
        for p in &piezas {
            let cen_x = (p.g.lo[0] + p.g.hi[0]) / 2.0;
            assert_eq!(p.ancho > corte, cen_x > 50.0, "pieza en x={cen_x} con ancho {}", p.ancho);
        }
    }
}
