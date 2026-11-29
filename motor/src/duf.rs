//! Lector de Deswik.CAD .duf: capas, sólidos (clase 206) con su malla y todos sus atributos.
//!
//! Estructura: fichero Snappy framed; tras descomprimir, los últimos 100 bytes llevan el inicio del
//! índice (int64 en N-92). El índice son registros clase 1321 con: 1334 clase del objeto (767 capa,
//! 206 sólido, 71 polilínea), 1333 guid, 1335 guid de capa, 1322/1344 inicio/fin del bloque del objeto,
//! 1429/1430 rango del diccionario de atributos (0x1F) y 1428 nombre.
//! En el bloque del sólido: caras `06 DF010000` (int32, lazos terminados en -1, base 1; normalmente
//! a,b,c,a,-1) y vértices `06 E4010000` (3 doubles por vértice).
//! El lector de registros viene del motor de MinePlanner, comprobado con ficheros reales.

use crate::snappy;
use std::collections::{HashMap, HashSet};

type Res<T> = Result<T, String>;

pub(crate) struct R<'a> {
    pub(crate) b: &'a [u8],
}

impl<'a> R<'a> {
    pub(crate) fn chk(&self, o: usize, n: usize) -> Res<()> {
        if o + n > self.b.len() { Err(format!("lectura fuera del fichero @{o}")) } else { Ok(()) }
    }
    pub(crate) fn u8(&self, o: usize) -> Res<u8> { self.chk(o, 1)?; Ok(self.b[o]) }
    pub(crate) fn u32(&self, o: usize) -> Res<u32> { self.chk(o, 4)?; Ok(u32::from_le_bytes(self.b[o..o + 4].try_into().unwrap())) }
    pub(crate) fn i32(&self, o: usize) -> Res<i32> { Ok(self.u32(o)? as i32) }
    pub(crate) fn i64(&self, o: usize) -> Res<i64> { self.chk(o, 8)?; Ok(i64::from_le_bytes(self.b[o..o + 8].try_into().unwrap())) }
    pub(crate) fn f64(&self, o: usize) -> Res<f64> { self.chk(o, 8)?; Ok(f64::from_le_bytes(self.b[o..o + 8].try_into().unwrap())) }
    pub(crate) fn varint(&self, mut o: usize) -> Res<(usize, usize)> {
        let (mut v, mut s) = (0usize, 0u32);
        loop {
            let x = self.u8(o)?;
            o += 1;
            v |= ((x & 0x7f) as usize) << s;
            if x & 0x80 == 0 { return Ok((v, o)); }
            s += 7;
        }
    }
    pub(crate) fn skip(&self, tag: u8, o: usize) -> Res<usize> {
        Ok(match tag {
            0x03 | 0x19 => o + 16,
            0x06 => {
                let cnt = self.i32(o)? as usize;
                let mut o = o + 4;
                let et = self.u8(o)?;
                o += 1;
                let mut flag = 0;
                if et == 0x1c { flag = self.u8(o)?; o += 1; }
                self.skip_arr(et, flag, cnt, o)?
            }
            0x07 => o + 4 + self.i32(o)? as usize,
            0x08 | 0x09 => o + 1,
            0x0c | 0x10 | 0x11 => o + 8,
            0x0d | 0x0e | 0x0f | 0x16 => o + 4,
            0x13 | 0x14 => o + 2,
            0x15 => { let (ln, o2) = self.varint(o)?; o2 + ln }
            0x18 => o + 12,
            0x1b => o + 24,
            0x12 => self.skip_members(o + 8)?,
            0x01 => o + 25,
            _ => return Err(format!("tipo desconocido {tag:#04x} @{o}")),
        })
    }
    pub(crate) fn skip_arr(&self, et: u8, flag: u8, cnt: usize, mut o: usize) -> Res<usize> {
        Ok(match et {
            0x1c => if flag == 1 { o + 32 * cnt } else { o + 24 * cnt },
            0x0e | 0x0f | 0x0d => o + 4 * cnt,
            0x0c | 0x10 => o + 8 * cnt,
            0x1b => o + 24 * cnt,
            0x12 => {
                for _ in 0..cnt {
                    o += 1;
                    if self.u32(o)? == 0 { o += 4; }
                    o += 4;
                    o = self.skip_members(o)?;
                }
                o
            }
            _ => return Err(format!("array desconocido {et:#04x} @{o}")),
        })
    }
    pub(crate) fn skip_members(&self, mut o: usize) -> Res<usize> {
        loop {
            let tag = self.u8(o)?;
            o += 1;
            if tag == 0x02 { return Ok(o); }
            o = self.skip(tag, o + 4)?;
        }
    }
    fn record(&self, mut o: usize) -> Res<(Rec, usize)> {
        let r0 = o;
        o += 1; // 0x12
        if self.u32(o)? == 0 { o += 4; }
        o += 4;
        let mut rc = Rec { r0, ..Default::default() };
        loop {
            let tag = self.u8(o)?;
            o += 1;
            if tag == 0x02 { rc.r1 = o; return Ok((rc, o)); }
            let idc = self.i32(o)?;
            o += 4;
            rc.campos.push((idc, tag, o));
            match tag {
                0x10 => {
                    let v = self.i64(o)?;
                    o += 8;
                    match idc {
                        1322 => rc.start = v,
                        1344 => rc.end = v,
                        1429 => { rc.attr_a = v; rc.has_attr = true; }
                        1430 => rc.attr_b = v,
                        _ => {}
                    }
                }
                0x0f => {
                    let v = self.u32(o)? as i64;
                    o += 4;
                    if idc == 1334 { rc.cls = v; }
                }
                0x0e => o += 4,
                0x15 => {
                    let (ln, o2) = self.varint(o)?;
                    self.chk(o2, ln)?;
                    if idc == 1428 { rc.name = String::from_utf8_lossy(&self.b[o2..o2 + ln]).into_owned(); }
                    o = o2 + ln;
                }
                0x19 | 0x03 => {
                    self.chk(o, 16)?;
                    let mut g = [0u8; 16];
                    g.copy_from_slice(&self.b[o..o + 16]);
                    o += 16;
                    if idc == 1333 { rc.guid = g; } else if idc == 1335 { rc.lguid = g; }
                }
                _ => o = self.skip(tag, o)?,
            }
        }
    }
    /// todos los atributos del diccionario (0x1F) que empieza en `a`, como texto
    fn dict(&self, a: usize) -> Res<Vec<(String, String)>> {
        let mut o = a;
        let mut res = Vec::new();
        if self.u8(o)? != 0x1f { return Ok(res); }
        o += 5;
        let n = self.i32(o)? as usize;
        o += 4;
        for _ in 0..n {
            let (ln, o2) = self.varint(o)?;
            self.chk(o2, ln)?;
            let key = String::from_utf8_lossy(&self.b[o2..o2 + ln]).into_owned();
            o = o2 + ln;
            let mut val = String::new();
            while self.u8(o)? != 0x02 {
                let tag = self.u8(o)?;
                o += 1;
                let sig = match tag {
                    0x15 => {
                        let (l, o3) = self.varint(o)?;
                        self.chk(o3, l)?;
                        val = String::from_utf8_lossy(&self.b[o3..o3 + l]).into_owned();
                        o3 + l
                    }
                    0x0e => { val = self.i32(o)?.to_string(); o + 4 }
                    0x0f => { val = self.u32(o)?.to_string(); o + 4 }
                    0x10 => { val = self.i64(o)?.to_string(); o + 8 }
                    0x0c => { let x = self.f64(o)?; val = if x.fract() == 0.0 && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }; o + 8 }
                    0x08 | 0x09 => { val = if self.u8(o)? != 0 { "true".into() } else { "false".into() }; o + 1 }
                    _ => self.skip(tag, o)?,
                };
                o = sig;
            }
            o += 1;
            res.push((key, val));
        }
        Ok(res)
    }
}

#[derive(Default)]
pub(crate) struct Rec {
    /// posición del registro en el índice: [r0, r1)
    pub(crate) r0: usize,
    pub(crate) r1: usize,
    /// campos del registro: (id, tipo, posición del valor)
    pub(crate) campos: Vec<(i32, u8, usize)>,
    pub(crate) cls: i64,
    pub(crate) guid: [u8; 16],
    pub(crate) lguid: [u8; 16],
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) attr_a: i64,
    pub(crate) attr_b: i64,
    pub(crate) has_attr: bool,
    pub(crate) name: String,
}


const FAC: [u8; 5] = [0x06, 0xdf, 0x01, 0x00, 0x00];
const VER: [u8; 5] = [0x06, 0xe4, 0x01, 0x00, 0x00];

fn find(s: &[u8], p: &[u8; 5]) -> Option<usize> { s.windows(5).position(|w| w == p) }

pub fn guid_txt(g: &[u8; 16]) -> String { g.iter().map(|b| format!("{b:02x}")).collect() }

pub struct Capa {
    pub guid: [u8; 16],
    pub nombre: String,
    pub sol: u32,
    pub tri: u64,
    pub pol: u32,
}

pub struct Solido {
    pub guid: [u8; 16],
    pub capa: String,
    pub attrs: Vec<(String, String)>,
    /// x,y,z… en coordenadas reales (m)
    pub verts: Vec<f64>,
    /// triángulos a,b,c base 0
    pub tris: Vec<i32>,
}

/// Un .duf descomprimido con su índice.
#[allow(dead_code)]
pub struct Abierto {
    pub(crate) dec: Vec<u8>,
    pub(crate) idx: Vec<Rec>,
    /// posición del primer registro del índice (int64 en N-92)
    pub(crate) primero: usize,
    pub capas: Vec<Capa>,
    pub registros: usize,
}

pub fn es_duf(cab: &[u8]) -> bool { cab.len() >= 10 && &cab[..10] == b"\xff\x06\x00\x00sNaPpY" }

/// Descomprime y lee el índice. `raw` son los bytes del fichero tal cual.
pub fn abrir(raw: &[u8]) -> Res<Abierto> {
    if !es_duf(raw) {
        return Err("no tiene el formato de un .duf de Deswik (no empieza por la cabecera Snappy). Si es un .dcf, pásame el resultado de «Reductor_solidos.exe --info» de este fichero para añadir su lector".into());
    }
    let dec = snappy::framed(raw)?;
    let n = dec.len();
    if n < 100 { return Err(".duf demasiado corto".into()); }
    let mut idx = Vec::new();
    let primero;
    {
        let r = R { b: &dec };
        let tr = n - 100;
        let mut o = r.i64(n - 92)? as usize;
        primero = o;
        while o < tr && dec[o] == 0x12 {
            let (rc, o2) = r.record(o)?;
            idx.push(rc);
            o = o2;
        }
    }
    if idx.is_empty() { return Err("el .duf no tiene índice legible".into()); }
    let mut capas: Vec<Capa> = idx.iter().filter(|rc| rc.cls == 767).map(|rc| Capa { guid: rc.guid, nombre: rc.name.clone(), sol: 0, tri: 0, pol: 0 }).collect();
    let pos: HashMap<[u8; 16], usize> = capas.iter().enumerate().map(|(i, c)| (c.guid, i)).collect();
    let r = R { b: &dec };
    for rc in &idx {
        let Some(&i) = pos.get(&rc.lguid) else { continue };
        match rc.cls {
            206 => {
                capas[i].sol += 1;
                let (s0, s1) = (rc.start as usize, rc.end as usize);
                if s1 <= n && s0 < s1 {
                    if let Some(pf) = find(&dec[s0..s1], &FAC) {
                        if let Ok(nf) = r.i32(s0 + pf + 5) { capas[i].tri += (nf.max(0) as u64) / 5; }
                    }
                }
            }
            71 => capas[i].pol += 1,
            _ => {}
        }
    }
    capas.sort_by(|a, b| a.nombre.to_lowercase().cmp(&b.nombre.to_lowercase()));
    let registros = idx.len();
    Ok(Abierto { dec, idx, primero, capas, registros })
}

/// Posiciones de los arrays de caras y vértices de un sólido: (inicio del array, nº de enteros de caras,
/// inicio de los datos de caras, inicio del array de vértices, nº de vértices, inicio de los datos de vértices)
pub(crate) struct Arrays { pub fa: usize, pub nf: usize, pub fd: usize, pub va: usize, pub nv: usize, pub vd: usize }

pub(crate) fn arrays(dec: &[u8], rc: &Rec) -> Option<Arrays> {
    let (s0, s1) = (rc.start as usize, rc.end as usize);
    if s1 > dec.len() || s0 >= s1 { return None; }
    let blk = &dec[s0..s1];
    let (pf, pv) = (find(blk, &FAC)?, find(blk, &VER)?);
    let r = R { b: dec };
    let (fa, va) = (s0 + pf, s0 + pv);
    let nf = r.i32(fa + 5).ok()? as usize;
    let nv = r.i32(va + 5).ok()? as usize;
    let (fd, vd) = (fa + 10, va + 10);
    if fd + 4 * nf > s1 || vd + 24 * nv > s1 { return None; }
    Some(Arrays { fa, nf, fd, va, nv, vd })
}

/// Lazos de caras (base 1, terminados en -1) → triángulos base 0. None si están mal.
pub(crate) fn triangula(dec: &[u8], a: &Arrays) -> Option<Vec<i32>> {
    let mut tris = Vec::with_capacity(a.nf / 5 * 3);
    let mut lazo: Vec<i32> = Vec::with_capacity(8);
    for k in 0..a.nf {
        let x = i32::from_le_bytes(dec[a.fd + 4 * k..a.fd + 4 * k + 4].try_into().unwrap());
        if x != -1 {
            if x < 1 || x as usize > a.nv { return None; }
            lazo.push(x - 1);
            continue;
        }
        if lazo.len() > 1 && lazo[0] == lazo[lazo.len() - 1] { lazo.pop(); }
        if lazo.len() < 3 { return None; }
        for j in 1..lazo.len() - 1 { tris.extend_from_slice(&[lazo[0], lazo[j], lazo[j + 1]]); }
        lazo.clear();
    }
    if !lazo.is_empty() || tris.is_empty() { return None; }
    Some(tris)
}

pub(crate) fn vertices(dec: &[u8], a: &Arrays) -> Vec<f64> {
    (0..a.nv * 3).map(|j| f64::from_le_bytes(dec[a.vd + 8 * j..a.vd + 8 * j + 8].try_into().unwrap())).collect()
}

/// Posición del valor de cada atributo del diccionario (0x1F) que empieza en `a`: (clave, tipo, posición)
pub(crate) fn dict_pos(dec: &[u8], a: usize) -> Res<Vec<(String, u8, usize)>> {
    let r = R { b: dec };
    let mut o = a;
    let mut res = Vec::new();
    if r.u8(o)? != 0x1f { return Ok(res); }
    o += 5;
    let n = r.i32(o)? as usize;
    o += 4;
    for _ in 0..n {
        let (ln, o2) = r.varint(o)?;
        r.chk(o2, ln)?;
        let key = String::from_utf8_lossy(&dec[o2..o2 + ln]).into_owned();
        o = o2 + ln;
        while r.u8(o)? != 0x02 {
            let tag = r.u8(o)?;
            o += 1;
            res.push((key.clone(), tag, o));
            o = r.skip(tag, o)?;
        }
        o += 1;
    }
    Ok(res)
}

impl Abierto {

    /// Nº de sólidos de las capas marcadas.
    pub fn cuenta(&self, marcadas: &HashSet<[u8; 16]>) -> usize {
        self.idx.iter().filter(|rc| rc.cls == 206 && marcadas.contains(&rc.lguid)).count()
    }

    /// Recorre los sólidos de las capas marcadas. `emite` devuelve false para parar.
    /// Devuelve cuántas mallas se descartaron por estar mal.
    pub fn solidos(&self, marcadas: &HashSet<[u8; 16]>, mut emite: impl FnMut(Solido) -> bool) -> Res<usize> {
        let dec = &self.dec;
        let r = R { b: dec };
        let nombres: HashMap<[u8; 16], &str> = self.capas.iter().map(|c| (c.guid, c.nombre.as_str())).collect();
        let mut malas = 0;
        for rc in &self.idx {
            if rc.cls != 206 || !marcadas.contains(&rc.lguid) { continue; }
            let attrs = if rc.has_attr { r.dict(rc.attr_a as usize).unwrap_or_default() } else { Vec::new() };
            let Some(ar) = arrays(dec, rc) else { malas += 1; continue };
            let Some(tris) = triangula(dec, &ar) else { malas += 1; continue };
            let verts = vertices(dec, &ar);
            let capa = nombres.get(&rc.lguid).copied().unwrap_or("").to_string();
            if !emite(Solido { guid: rc.guid, capa, attrs, verts, tris }) { break; }
        }
        Ok(malas)
    }

    /// Cabecera del índice y trailer en hexadecimal, y campos del primer registro de cada clase (para diagnosticar)
    pub fn trailer_txt(&self) -> String {
        let n = self.dec.len();
        let hx = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ");
        let ini = self.idx.iter().map(|rc| rc.attr_b.max(rc.end)).max().unwrap_or(0).max(0) as usize;
        let cab = &self.dec[ini.min(self.primero)..self.primero];
        let mut s = format!("cabecera del índice ({} bytes, desde {ini}): {}\ntrailer (100 bytes): {}\n", cab.len(), hx(&cab[..cab.len().min(400)]), hx(&self.dec[n - 100..]));
        let mut vistas = HashSet::new();
        for rc in &self.idx {
            if !vistas.insert(rc.cls) || vistas.len() > 30 { continue; }
            s.push_str(&format!("registro de clase {}: {}\n", rc.cls, rc.campos.iter().map(|(id, t, _)| format!("{id}:{t:#04x}")).collect::<Vec<_>>().join(" ")));
        }
        s
    }

    /// Resumen de la estructura, para diagnosticar ficheros que no se leen bien.
    pub fn informe(&self) -> String {
        let mut por: HashMap<i64, usize> = HashMap::new();
        for rc in &self.idx { *por.entry(rc.cls).or_default() += 1; }
        let mut v: Vec<_> = por.into_iter().collect();
        v.sort();
        let mut s = format!("descomprimido: {} bytes\nregistros del índice: {}\nclases (clase: nº): {}\ncapas: {}\n", self.dec.len(), self.idx.len(),
            v.iter().map(|(c, k)| format!("{c}: {k}")).collect::<Vec<_>>().join(", "), self.capas.len());
        for c in &self.capas { s.push_str(&format!("  {} · {} sólidos · {} tri · {} polilíneas\n", c.nombre, c.sol, c.tri, c.pol)); }
        let r = R { b: &self.dec };
        if let Some(rc) = self.idx.iter().find(|rc| rc.cls == 206 && rc.has_attr) {
            if let Ok(a) = r.dict(rc.attr_a as usize) {
                s.push_str("atributos del primer sólido:\n");
                for (k, v) in a { s.push_str(&format!("  {k} = {v}\n")); }
            }
        }
        s
    }
}
