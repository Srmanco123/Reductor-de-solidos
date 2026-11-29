//! Lectores en flujo: DXF de Deswik (POLYFACE MESH y 3DFACE con XDATA) y .tridb de Micromine (SQLite).
//! Portados de red/dxf.js y red/tridb.js. Entregan piezas con `emite`; si devuelve false, se para.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

type Res<T> = Result<T, String>;

/// Lo que entrega un lector: una malla con sus coordenadas reales y sus atributos.
#[derive(Default, Clone)]
pub struct Cruda {
    pub id: String,
    pub capa: String,
    pub mina: String,
    pub cutoff: String,
    pub attrs: Vec<(String, String)>,
    pub guid: Option<[u8; 16]>,
    pub p: Vec<f64>,
    pub f: Vec<i32>,
}

/// caras máximas de un cubo de 3DFACE antes de entregarlo
const LIM: usize = 120_000;
const TOPE_BUFFER: usize = 1_000_000;
/// m, teselas de 3DFACE sin ID
const TESELA_3DF: f64 = 500.0;

struct Cubo { meta: Cruda, v: Vec<f64> }

struct Teselas { c: HashMap<String, Cubo>, total: usize }

impl Teselas {
    fn vacia(&mut self, clave: &str, emite: &mut dyn FnMut(Cruda) -> bool) -> bool {
        let Some(b) = self.c.remove(clave) else { return true };
        let n = b.v.len() / 9;
        self.total -= n;
        if n == 0 { return true; }
        let mut m = b.meta;
        m.f = (0..(n * 3) as i32).collect();
        m.p = b.v;
        emite(m)
    }
    fn vacia_todo(&mut self, emite: &mut dyn FnMut(Cruda) -> bool) -> bool {
        let ks: Vec<String> = self.c.keys().cloned().collect();
        for k in ks { if !self.vacia(&k, emite) { return false; } }
        true
    }
}

fn attr<'a>(a: &'a [(String, String)], k: &str) -> &'a str {
    a.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn num(v: &[u8]) -> f64 {
    let v = v.trim_ascii();
    std::str::from_utf8(v).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0)
}
fn ent(v: &[u8]) -> i64 {
    let v = v.trim_ascii();
    // camino rápido para enteros cortos (códigos y flags)
    if !v.is_empty() && v.len() <= 9 && v.iter().all(|c| c.is_ascii_digit()) { return v.iter().fold(0i64, |a, &c| a * 10 + (c - b'0') as i64); }
    std::str::from_utf8(v).ok().and_then(|s| s.parse().ok()).unwrap_or(0)
}
fn txt(v: &[u8]) -> String { v.iter().map(|&b| b as char).collect::<String>().trim().to_string() } // latin1

/* ------------------------------- DXF: análisis en paralelo -------------------------------
   El fichero se lee en bloques de 32 MB cortados justo antes de una entidad («0» y luego un nombre). Cada bloque
   se analiza en un hilo y da una lista de sucesos (cabecera de POLYLINE, vértice, cara, fin, 3DFACE, sección);
   el hilo principal los aplica en orden, así que el resultado es el mismo que leyendo de corrido. */

struct Cab { capa: String, f70: i64, a: Vec<(String, String)> }
struct Cara3 { capa: String, a: Vec<(String, String)>, q: [f64; 12], q9: bool }

enum Ev {
    Seccion(String),
    FinSeccion,
    Poly(Box<Cab>),
    V(f64, f64, f64),
    F(i32, i32, i32, i32),
    Fin,
    Cara(Box<Cara3>),
}

const BLOQUE: usize = 32 << 20;

/// ¿empieza una entidad en la línea que comienza en `i`? (línea «0» y la siguiente empieza por una letra)
fn es_inicio(b: &[u8], i: usize) -> bool {
    let fin = match b[i..].iter().position(|&c| c == b'\n') { Some(k) => i + k, None => return false };
    if b[i..fin].trim_ascii() != b"0" { return false; }
    b.get(fin + 1..).and_then(|r| r.iter().find(|c| !c.is_ascii_whitespace())).map_or(false, |c| c.is_ascii_alphabetic())
}

/// último inicio de entidad en `b` (posición del principio de su línea «0»), mirando como mucho los últimos 8 MB
fn ultimo_inicio(b: &[u8]) -> Option<usize> {
    let tope = b.len().saturating_sub(8 << 20);
    let mut j = b.len();
    while j > tope {
        let k = b[..j].iter().rposition(|&c| c == b'\n')?;
        if k + 1 < b.len() && es_inicio(b, k + 1) && k + 1 > 0 { return Some(k + 1); }
        j = k;
    }
    None
}

/// Analiza un bloque que empieza en una línea de código.
fn lexa(b: &[u8]) -> Vec<Ev> {
    let mut out = Vec::with_capacity(b.len() / 120);
    // entidad abierta: 0 nada, 1 POLYLINE, 2 VERTEX, 3 SEQEND, 4 3DFACE, 5 SECTION
    let mut k = 0u8;
    let (mut capa, mut f70, mut idx, mut xyz, mut q, mut q9) = (String::new(), 0i64, [0i64; 4], [0f64; 3], [0f64; 12], false);
    let mut at: Vec<(String, String)> = Vec::new();
    let mut app = String::new();
    let cierra = |out: &mut Vec<Ev>, k: u8, capa: &mut String, f70: i64, idx: [i64; 4], xyz: [f64; 3], q: [f64; 12], q9: bool, at: &mut Vec<(String, String)>| {
        match k {
            1 => out.push(Ev::Poly(Box::new(Cab { capa: std::mem::take(capa), f70, a: std::mem::take(at) }))),
            2 => {
                if f70 & 64 != 0 { out.push(Ev::V(xyz[0], xyz[1], xyz[2])); }
                else if f70 & 128 != 0 { out.push(Ev::F(idx[0].unsigned_abs() as i32, idx[1].unsigned_abs() as i32, idx[2].unsigned_abs() as i32, idx[3].unsigned_abs() as i32)); }
            }
            3 => out.push(Ev::Fin),
            4 => out.push(Ev::Cara(Box::new(Cara3 { capa: std::mem::take(capa), a: std::mem::take(at), q, q9 }))),
            _ => {}
        }
    };
    let mut i = 0;
    let n = b.len();
    while i < n {
        let Some(j) = b[i..].iter().position(|&c| c == b'\n') else { break };
        let codigo = ent(&b[i..i + j]);
        let v0 = i + j + 1;
        let fin = b[v0..].iter().position(|&c| c == b'\n').map_or(n, |k| v0 + k);
        let v = &b[v0..fin];
        i = fin + 1;
        match codigo {
            0 => {
                cierra(&mut out, k, &mut capa, f70, idx, xyz, q, q9, &mut at);
                let nom = v.trim_ascii();
                k = match nom { b"POLYLINE" => 1, b"VERTEX" => 2, b"SEQEND" => 3, b"3DFACE" => 4, b"SECTION" => 5, _ => 0 };
                if nom == b"ENDSEC" { out.push(Ev::FinSeccion); }
                capa.clear(); f70 = 0; idx = [0; 4]; xyz = [0.0; 3]; q = [0.0; 12]; q9 = false; at.clear(); app.clear();
            }
            _ if k == 0 => {}
            2 if k == 5 => { out.push(Ev::Seccion(txt(v))); k = 0; }
            10 => { xyz[0] = num(v); if k == 4 { q[0] = xyz[0]; } }
            20 => { xyz[1] = num(v); if k == 4 { q[1] = xyz[1]; } }
            30 => { xyz[2] = num(v); if k == 4 { q[2] = xyz[2]; } }
            70 => f70 = ent(v),
            71..=74 => idx[(codigo - 71) as usize] = ent(v),
            _ if k == 2 || k == 3 => {}
            11..=13 | 21..=23 | 31..=33 if k == 4 => { let x = (3 * (codigo % 10) + (codigo / 10 - 1)) as usize; q[x] = num(v); if x >= 9 { q9 = true; } }
            8 => capa = txt(v),
            1001 => app = txt(v).to_uppercase(),
            1000..=1071 => { if !app.is_empty() && !at.iter().any(|(x, _)| *x == app) { at.push((app.clone(), txt(v))); } }
            _ => {}
        }
    }
    cierra(&mut out, k, &mut capa, f70, idx, xyz, q, q9, &mut at);
    out
}

fn meta(capa: String, a: Vec<(String, String)>) -> Cruda {
    Cruda { id: attr(&a, "ID").trim().to_string(), mina: attr(&a, "MINA").trim().to_string(), cutoff: attr(&a, "CUTOFF").trim().to_string(), capa, attrs: a, ..Default::default() }
}

struct Poly { meta: Cruda, v: Vec<f64>, f: Vec<i32> }

/// Aplica los sucesos en orden: arma las POLYFACE y agrupa las 3DFACE.
struct Maquina { sec: String, poly: Option<Poly>, t3: Teselas, ult: Option<String>, caras: u64 }

impl Maquina {
    fn ev(&mut self, e: Ev, emite: &mut dyn FnMut(Cruda) -> bool) -> bool {
        match e {
            Ev::Seccion(s) => self.sec = s,
            Ev::FinSeccion => self.sec.clear(),
            Ev::Poly(c) => {
                self.poly = if c.f70 & 64 != 0 && self.sec == "ENTITIES" { Some(Poly { meta: meta(c.capa, c.a), v: Vec::new(), f: Vec::new() }) } else { None };
            }
            Ev::V(x, y, z) => if let Some(p) = self.poly.as_mut() { p.v.extend_from_slice(&[x, y, z]); },
            Ev::F(a, b, c, d) => if let Some(p) = self.poly.as_mut() {
                if a != 0 && b != 0 && c != 0 { p.f.extend_from_slice(&[a - 1, b - 1, c - 1]); self.caras += 1; }
                if a != 0 && c != 0 && d != 0 && d != c { p.f.extend_from_slice(&[a - 1, c - 1, d - 1]); self.caras += 1; }
            },
            Ev::Fin => {
                if let Some(p) = self.poly.take() {
                    let nv = (p.v.len() / 3) as i32;
                    if !p.f.is_empty() && p.f.iter().all(|&i| i >= 0 && i < nv) {
                        let mut m = p.meta;
                        m.p = p.v;
                        m.f = p.f;
                        return emite(m);
                    }
                }
            }
            Ev::Cara(c) => {
                if self.sec != "ENTITIES" { return true; }
                let (q, q9) = (c.q, c.q9);
                let m = meta(c.capa, c.a);
                let clave = if !m.id.is_empty() { format!("i:{}", m.id) } else {
                    let (cx, cy) = ((q[0] + q[3] + q[6]) / 3.0, (q[1] + q[4] + q[7]) / 3.0);
                    format!("c:{}|{},{}", m.capa, (cx / TESELA_3DF).floor(), (cy / TESELA_3DF).floor())
                };
                if let Some(u) = self.ult.take() {
                    if u != clave && u.starts_with("i:") && self.t3.c.get(&u).map_or(false, |b| b.v.len() / 9 >= 5000) && !self.t3.vacia(&u, emite) { return false; }
                }
                let b = self.t3.c.entry(clave.clone()).or_insert_with(|| Cubo { meta: m, v: Vec::new() });
                b.v.extend_from_slice(&q[..9]);
                let mut n = 1;
                if q9 && (q[9] != q[6] || q[10] != q[7] || q[11] != q[8]) {
                    b.v.extend_from_slice(&[q[0], q[1], q[2], q[6], q[7], q[8], q[9], q[10], q[11]]);
                    n = 2;
                }
                let lleno = b.v.len() / 9 >= LIM;
                self.t3.total += n;
                self.caras += n as u64;
                if lleno && !self.t3.vacia(&clave, emite) { return false; }
                if self.t3.total > TOPE_BUFFER && !self.t3.vacia_todo(emite) { return false; }
                self.ult = Some(clave);
            }
        }
        true
    }
}

/// Lee un DXF en todos los núcleos. `prog(fracción)` se llama de vez en cuando. Devuelve el nº de caras leídas.
pub fn leer_dxf(ruta: &std::path::Path, prog: &(dyn Fn(f64) + Sync), emite: &mut dyn FnMut(Cruda) -> bool) -> Res<u64> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, sync_channel};
    use std::sync::Mutex;
    let mut fich = File::open(ruta).map_err(|e| format!("no se puede abrir: {e}"))?;
    let largo = fich.metadata().map(|m| m.len()).unwrap_or(0).max(1);
    let hilos = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 16);
    let para = AtomicBool::new(false);
    let mut maq = Maquina { sec: String::new(), poly: None, t3: Teselas { c: HashMap::new(), total: 0 }, ult: None, caras: 0 };
    let mut error: Option<String> = None;
    let (tx_b, rx_b) = sync_channel::<(u64, Vec<u8>, u64)>(hilos);
    let rx_b = Mutex::new(rx_b);
    let (tx_e, rx_e) = channel::<(u64, Vec<Ev>, u64)>();
    std::thread::scope(|s| {
        // lector: bloques cortados en el principio de una entidad
        let lector = s.spawn(|| -> Res<()> {
            let tx_b = tx_b;
            let mut resto: Vec<u8> = Vec::new();
            let (mut seq, mut leido) = (0u64, 0u64);
            loop {
                if para.load(Ordering::Relaxed) { return Ok(()); }
                let mut b = std::mem::take(&mut resto);
                let ini = b.len();
                b.resize(ini + BLOQUE, 0);
                let mut k = 0;
                while ini + k < b.len() {
                    let r = fich.read(&mut b[ini + k..]).map_err(|e| format!("error de lectura: {e}"))?;
                    if r == 0 { break; }
                    k += r;
                }
                b.truncate(ini + k);
                leido += k as u64;
                if k == 0 {
                    if !b.is_empty() { let _ = tx_b.send((seq, b, leido)); }
                    return Ok(());
                }
                // se corta en el último inicio de entidad; lo que sigue va al bloque siguiente
                if let Some(c) = ultimo_inicio(&b).filter(|&c| c > 0) { resto = b.split_off(c); }
                if tx_b.send((seq, b, leido)).is_err() { return Ok(()); }
                seq += 1;
            }
        });
        for _ in 0..hilos {
            let (rx_b, tx_e) = (&rx_b, tx_e.clone());
            s.spawn(move || loop {
                let Ok((seq, b, leido)) = ({ let r = rx_b.lock().unwrap(); r.recv() }) else { break };
                if tx_e.send((seq, lexa(&b), leido)).is_err() { break; }
            });
        }
        drop(tx_e);
        // aplica los sucesos en orden
        let mut pendientes: std::collections::BTreeMap<u64, (Vec<Ev>, u64)> = Default::default();
        let mut sig = 0u64;
        'fuera: for (seq, evs, leido) in rx_e.iter() {
            pendientes.insert(seq, (evs, leido));
            while let Some((evs, leido)) = pendientes.remove(&sig) {
                for e in evs { if !maq.ev(e, emite) { para.store(true, Ordering::Relaxed); break 'fuera; } }
                prog(leido as f64 / largo as f64);
                sig += 1;
            }
        }
        para.store(true, Ordering::Relaxed);
        // vacía los canales para que el lector y los hilos terminen
        drop(rx_b.lock().map(|r| while r.try_recv().is_ok() {}));
        if let Ok(Err(e)) = lector.join() { error = Some(e); }
    });
    if let Some(e) = error { return Err(e); }
    if !para.load(std::sync::atomic::Ordering::Relaxed) || maq.poly.is_none() { maq.t3.vacia_todo(emite); }
    Ok(maq.caras)
}

/* ---------------------------------- .tridb (SQLite por ventanas) ---------------------------------- */

#[derive(Clone)]
enum Val { Nulo, Int(i64), Real(f64), Blob(Vec<u8>), Texto(String) }

impl Val {
    fn clave(&self, fila: i64) -> i64 { match self { Val::Int(x) => *x, _ => fila } }
    fn texto(&self) -> Option<String> {
        match self { Val::Texto(s) => Some(s.clone()), Val::Int(x) => Some(x.to_string()), Val::Real(x) => Some(x.to_string()), _ => None }
    }
}

struct Sqlite { f: File, ps: usize, u: usize, cache: HashMap<u64, Vec<u8>>, orden: Vec<u64>, ult: u64 }

impl Sqlite {
    fn abre(ruta: &std::path::Path) -> Res<Sqlite> {
        let mut f = File::open(ruta).map_err(|e| format!("no se puede abrir: {e}"))?;
        let mut h = [0u8; 100];
        f.read_exact(&mut h).map_err(|_| "fichero demasiado corto".to_string())?;
        if &h[..15] != b"SQLite format 3" { return Err("no es una base SQLite".into()); }
        let mut ps = ((h[16] as usize) << 8) | h[17] as usize;
        if ps == 1 { ps = 65536; }
        let enc = u32::from_be_bytes([h[56], h[57], h[58], h[59]]);
        if enc != 0 && enc != 1 { return Err("codificación de texto no UTF-8".into()); }
        Ok(Sqlite { f, ps, u: ps - h[20] as usize, cache: HashMap::new(), orden: Vec::new(), ult: 0 })
    }
    fn pagina(&mut self, n: u64) -> Res<Vec<u8>> {
        self.ult = n;
        if let Some(p) = self.cache.get(&n) { return Ok(p.clone()); }
        let mut b = vec![0u8; self.ps];
        self.f.seek(SeekFrom::Start((n - 1) * self.ps as u64)).map_err(|e| e.to_string())?;
        self.f.read_exact(&mut b).map_err(|e| format!("página {n} ilegible: {e}"))?;
        self.cache.insert(n, b.clone());
        self.orden.push(n);
        if self.orden.len() > 256 { let v = self.orden.remove(0); self.cache.remove(&v); }
        Ok(b)
    }
    /// recorre una tabla (árbol B de rowid) en orden
    fn tabla(&mut self, raiz: u64, cols: Option<&[bool]>, fila: &mut dyn FnMut(i64, Vec<Val>) -> bool) -> Res<()> {
        let u = self.u;
        let (x, m) = (u - 35, (u - 12) * 32 / 255 - 23);
        let mut pila = vec![raiz];
        let be4 = |b: &[u8], o: usize| u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as u64;
        while let Some(n) = pila.pop() {
            let pg = self.pagina(n)?;
            let h = if n == 1 { 100 } else { 0 };
            let tipo = pg[h];
            let nc = ((pg[h + 3] as usize) << 8) | pg[h + 4] as usize;
            if tipo == 5 {
                let der = be4(&pg, h + 8);
                let mut hijos = Vec::with_capacity(nc + 1);
                for i in 0..nc { let c = ((pg[h + 12 + 2 * i] as usize) << 8) | pg[h + 13 + 2 * i] as usize; hijos.push(be4(&pg, c)); }
                hijos.push(der);
                for &hj in hijos.iter().rev() { pila.push(hj); }
            } else if tipo == 13 {
                for i in 0..nc {
                    let c = ((pg[h + 8 + 2 * i] as usize) << 8) | pg[h + 9 + 2 * i] as usize;
                    let (p, o) = varint(&pg, c);
                    let (rowid, o) = varint(&pg, o);
                    let p = p as usize;
                    let mut local = p;
                    if p > x { let k = m + ((p - m) % (u - 4)); local = if k <= x { k } else { m }; }
                    if o + local > pg.len() { return Err("celda fuera de la página".into()); }
                    let datos = if local == p { pg[o..o + p].to_vec() } else {
                        let mut d = Vec::with_capacity(p);
                        d.extend_from_slice(&pg[o..o + local]);
                        let mut sig = be4(&pg, o + local);
                        while sig != 0 && d.len() < p {
                            let op = self.pagina(sig)?;
                            let k = (u - 4).min(p - d.len());
                            d.extend_from_slice(&op[4..4 + k]);
                            sig = be4(&op, 0);
                        }
                        d
                    };
                    if !fila(rowid as i64, registro(&datos, cols)) { return Ok(()); }
                }
            } else {
                return Err(format!("página de árbol B no reconocida ({tipo})"));
            }
        }
        Ok(())
    }
}

fn varint(b: &[u8], o: usize) -> (u64, usize) {
    let mut v = 0u64;
    for i in 0..8 {
        let c = b.get(o + i).copied().unwrap_or(0);
        v = (v << 7) | (c & 127) as u64;
        if c < 128 { return (v, o + i + 1); }
    }
    ((v << 8) | b.get(o + 8).copied().unwrap_or(0) as u64, o + 9)
}

fn registro(b: &[u8], cols: Option<&[bool]>) -> Vec<Val> {
    let (hs, mut o) = varint(b, 0);
    let hs = (hs as usize).min(b.len());
    let mut tipos = Vec::new();
    while o < hs { let (t, o2) = varint(b, o); tipos.push(t); o = o2; }
    let mut out = Vec::with_capacity(tipos.len());
    let mut p = hs;
    for (i, &t) in tipos.iter().enumerate() {
        let quiero = cols.map_or(true, |c| c.get(i).copied().unwrap_or(false));
        let (n, v) = match t {
            0 => (0, Val::Nulo),
            1..=6 => {
                let n = [0usize, 1, 2, 3, 4, 6, 8][t as usize];
                let mut x: i64 = 0;
                if p + n <= b.len() {
                    for k in 0..n { x = (x << 8) | b[p + k] as i64; }
                    if n < 8 && n > 0 && b[p] & 0x80 != 0 { x -= 1i64 << (8 * n); }
                }
                (n, Val::Int(x))
            }
            7 => (8, if p + 8 <= b.len() { Val::Real(f64::from_be_bytes(b[p..p + 8].try_into().unwrap())) } else { Val::Nulo }),
            8 => (0, Val::Int(0)),
            9 => (0, Val::Int(1)),
            t if t >= 12 && t % 2 == 0 => { let n = ((t - 12) / 2) as usize; (n, if quiero && p + n <= b.len() { Val::Blob(b[p..p + n].to_vec()) } else { Val::Nulo }) }
            t if t >= 13 => { let n = ((t - 13) / 2) as usize; (n, if quiero && p + n <= b.len() { Val::Texto(String::from_utf8_lossy(&b[p..p + n]).into_owned()) } else { Val::Nulo }) }
            _ => (0, Val::Nulo),
        };
        out.push(v);
        p += n;
    }
    out
}

/// BLOB Geometry: [8 cab] y bloques [int64 longitud][int64 marca][datos]; marcas 1,2,3 = X,Y,Z (f64) y 4 = triángulos (i32)
fn blob_geo(b: &[u8]) -> Option<(Vec<f64>, Vec<i32>)> {
    let mut off = 8;
    let mut bl: [Option<(usize, usize)>; 5] = [None; 5];
    while off + 16 <= b.len() {
        let ln = u64::from_le_bytes(b[off..off + 8].try_into().unwrap()) as usize;
        let fl = u32::from_le_bytes(b[off + 8..off + 12].try_into().unwrap()) as usize;
        if off + 16 + ln > b.len() { break; }
        if fl < 5 { bl[fl] = Some((off + 16, ln)); }
        off += 16 + ln;
    }
    let (x, y, z, f) = (bl[1]?, bl[2]?, bl[3]?, bl[4]?);
    let nv = x.1 / 8;
    if y.1 / 8 != nv || z.1 / 8 != nv { return None; }
    let d = |o: usize, i: usize| f64::from_le_bytes(b[o + 8 * i..o + 8 * i + 8].try_into().unwrap());
    let mut p = Vec::with_capacity(nv * 3);
    for i in 0..nv { p.extend_from_slice(&[d(x.0, i), d(y.0, i), d(z.0, i)]); }
    let fs: Vec<i32> = (0..f.1 / 4).map(|i| i32::from_le_bytes(b[f.0 + 4 * i..f.0 + 4 * i + 4].try_into().unwrap())).collect();
    if fs.iter().any(|&i| i < 0 || i as usize >= nv) { return None; }
    Some((p, fs))
}

/// Lee un .tridb de Micromine. Devuelve el nº de caras leídas.
pub fn leer_tridb(ruta: &std::path::Path, prog: &dyn Fn(f64), emite: &mut dyn FnMut(Cruda) -> bool) -> Res<u64> {
    let largo = std::fs::metadata(ruta).map(|m| m.len()).unwrap_or(1).max(1);
    let mut db = Sqlite::abre(ruta)?;
    let mut tablas: HashMap<String, (u64, String)> = HashMap::new();
    db.tabla(1, None, &mut |_, v| {
        if let (Some(Val::Texto(t)), Some(Val::Texto(n)), Some(Val::Int(r)), Some(Val::Texto(sql))) = (v.first(), v.get(1), v.get(3), v.get(4)) {
            if t == "table" { tablas.insert(n.to_lowercase(), (*r as u64, sql.clone())); }
        }
        true
    })?;
    let cols = |nombre: &str| -> Vec<String> {
        let Some((_, sql)) = tablas.get(nombre) else { return Vec::new() };
        let (Some(a), Some(b)) = (sql.find('('), sql.rfind(')')) else { return Vec::new() };
        sql[a + 1..b].split(',').map(|s| s.trim().split_whitespace().next().unwrap_or("").replace(['"', '`', '[', ']'], "").to_lowercase()).collect()
    };
    let ix = |c: &[String], col: &str| c.iter().position(|x| x == col);
    let Some((raiz_geo, _)) = tablas.get("geometry").cloned() else {
        return Err("no tiene la tabla Geometry: ¿es un .tridb de Micromine?".into());
    };
    // definiciones de atributos
    let mut defs: HashMap<i64, String> = HashMap::new();
    if let Some((raiz, _)) = tablas.get("userattributedefinition").cloned() {
        let c = cols("userattributedefinition");
        let (ii, inn) = (ix(&c, "id"), ix(&c, "name"));
        db.tabla(raiz, None, &mut |r, v| {
            let id = ii.and_then(|i| v.get(i)).map_or(r, |x| x.clave(r));
            if let Some(n) = inn.and_then(|i| v.get(i)).and_then(|x| x.texto()) { defs.insert(id, n); }
            true
        })?;
    }
    let mut vals: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    if let Some((raiz, _)) = tablas.get("userattributevalue").cloned() {
        if !defs.is_empty() {
            let c = cols("userattributevalue");
            let (it, ia, ixx, ii, ir) = (ix(&c, "triangulationid"), ix(&c, "attributeid"), ix(&c, "valuetext"), ix(&c, "valueinteger"), ix(&c, "valuereal"));
            db.tabla(raiz, None, &mut |r, v| {
                let g = |i: Option<usize>| i.and_then(|i| v.get(i));
                let (Some(t), Some(a)) = (g(it).map(|x| x.clave(r)), g(ia).map(|x| x.clave(-1))) else { return true };
                let Some(nombre) = defs.get(&a) else { return true };
                let val = [ixx, ii, ir].iter().filter_map(|&i| g(i).and_then(|x| x.texto())).next().unwrap_or_default();
                vals.entry(t).or_default().push((nombre.clone(), val.trim().to_string()));
                true
            })?;
        }
    }
    let mut nom: HashMap<i64, String> = HashMap::new();
    if let Some((raiz, _)) = tablas.get("generalinformation").cloned() {
        let c = cols("generalinformation");
        let (ii, inn) = (ix(&c, "id"), ix(&c, "name"));
        let quiero: Vec<bool> = (0..c.len()).map(|i| Some(i) == ii || Some(i) == inn).collect();
        db.tabla(raiz, Some(&quiero), &mut |r, v| {
            let id = ii.and_then(|i| v.get(i)).map_or(r, |x| x.clave(r));
            if let Some(n) = inn.and_then(|i| v.get(i)).and_then(|x| x.texto()) { nom.insert(id, n); }
            true
        })?;
    }
    let c = cols("geometry");
    let (ii, ig) = (ix(&c, "id"), ix(&c, "geometry"));
    let mut caras = 0u64;
    let mut bytes = 0u64;
    db.tabla(raiz_geo, None, &mut |r, v| {
        let gid = ii.and_then(|i| v.get(i)).map_or(r, |x| x.clave(r));
        let Some(Val::Blob(b)) = ig.and_then(|i| v.get(i)) else { return true };
        bytes += b.len() as u64;
        let mut sigue = true;
        if let Some((p, f)) = blob_geo(b) {
            if !f.is_empty() {
                caras += (f.len() / 3) as u64;
                let attrs = vals.get(&gid).cloned().unwrap_or_default();
                let busca = |k: &str| attrs.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.clone()).unwrap_or_default();
                let cr = Cruda { id: busca("ID"), mina: busca("MINA"), cutoff: busca("CUTOFF"), capa: nom.get(&gid).cloned().unwrap_or_else(|| gid.to_string()), attrs, guid: None, p, f };
                if !emite(cr) { sigue = false; }
            }
        }
        prog((bytes as f64 / largo as f64).min(0.99));
        sigue
    })?;
    prog(1.0);
    Ok(caras)
}
