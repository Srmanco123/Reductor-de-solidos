//! Copia filtrada y reducida de un .duf de Deswik.
//!
//! Qué hace: deja todos los objetos que no son entidades (capas, bloques, ajustes…) y las entidades de las
//! capas marcadas; en los sólidos reducidos cambia los arrays de caras y vértices, el área y el volumen
//! (escalado); rehace el hash y la caja de cada objeto, el recuento de entidades de cada capa, el índice y
//! el trailer. Lo que no cambia se copia byte a byte.
//!
//! Para no escribir nunca un fichero a ciegas, antes **comprueba que el original encaja con el formato
//! que se espera** (`comprueba`): objetos seguidos desde 0 hasta el índice, sin huecos; hash de cada objeto
//! y de sus atributos = xxHash64 de sus bytes; qué campo de la caja es cada coordenada. Si algo no cuadra,
//! no escribe y dice por qué. Después de escribir, vuelve a abrir la copia y la comprueba entera (`verifica`).

use crate::duf::{self, Abierto, Rec};
use std::collections::{HashMap, HashSet};

type Res<T> = Result<T, String>;
type Guid = [u8; 16];

/* --------------------------------------- xxHash64 --------------------------------------- */

const P1: u64 = 0x9E3779B185EBCA87;
const P2: u64 = 0xC2B2AE3D27D4EB4F;
const P3: u64 = 0x165667B19E3779F9;
const P4: u64 = 0x85EBCA77C2B2AE63;
const P5: u64 = 0x27D4EB2F165667C5;

#[inline]
fn ronda(acc: u64, x: u64) -> u64 { acc.wrapping_add(x.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1) }
#[inline]
fn mezcla(acc: u64, v: u64) -> u64 { (acc ^ ronda(0, v)).wrapping_mul(P1).wrapping_add(P4) }
#[inline]
fn l64(d: &[u8], i: usize) -> u64 { u64::from_le_bytes(d[i..i + 8].try_into().unwrap()) }

pub fn xxh64(d: &[u8], semilla: u64) -> u64 {
    let n = d.len();
    let mut i = 0;
    let mut h = if n >= 32 {
        let (mut v1, mut v2, mut v3, mut v4) = (semilla.wrapping_add(P1).wrapping_add(P2), semilla.wrapping_add(P2), semilla, semilla.wrapping_sub(P1));
        while i + 32 <= n {
            v1 = ronda(v1, l64(d, i));
            v2 = ronda(v2, l64(d, i + 8));
            v3 = ronda(v3, l64(d, i + 16));
            v4 = ronda(v4, l64(d, i + 24));
            i += 32;
        }
        let mut h = v1.rotate_left(1).wrapping_add(v2.rotate_left(7)).wrapping_add(v3.rotate_left(12)).wrapping_add(v4.rotate_left(18));
        for v in [v1, v2, v3, v4] { h = mezcla(h, v); }
        h
    } else {
        semilla.wrapping_add(P5)
    };
    h = h.wrapping_add(n as u64);
    while i + 8 <= n { h = (h ^ ronda(0, l64(d, i))).rotate_left(27).wrapping_mul(P1).wrapping_add(P4); i += 8; }
    if i + 4 <= n { h = (h ^ (u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as u64).wrapping_mul(P1)).rotate_left(23).wrapping_mul(P2).wrapping_add(P3); i += 4; }
    while i < n { h = (h ^ (d[i] as u64).wrapping_mul(P5)).rotate_left(11).wrapping_mul(P1); i += 1; }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^ (h >> 32)
}

/* --------------------------------------- campos --------------------------------------- */

const ID_INI: i32 = 1322;
const ID_FIN: i32 = 1344;
const ID_AT_INI: i32 = 1429;
const ID_AT_FIN: i32 = 1430;
const ID_HASH: i32 = 1331;
const ID_HASH_AT: i32 = 1431;
const ID_CAJA: [i32; 6] = [1324, 1325, 1326, 1327, 1328, 1329];
const AREA: [u8; 5] = [0x0c, 0x7a, 0x05, 0x00, 0x00];
const VOLUMEN: [u8; 5] = [0x0c, 0x7b, 0x05, 0x00, 0x00];
const CLASE_CAPA: i64 = 767;
const CLASE_BLOQUE: i64 = 569;
const CLASE_SOLIDO: i64 = 206;
const ID_CARAS: i32 = 479;
const ID_VERTICES: i32 = 484;

fn campo(rc: &Rec, id: i32) -> Option<(u8, usize)> { rc.campos.iter().find(|c| c.0 == id).map(|c| (c.1, c.2)) }

fn tam_tipo(t: u8) -> Option<usize> { match t { 0x0c | 0x10 | 0x11 => Some(8), 0x0d | 0x0e | 0x0f => Some(4), _ => None } }

fn lee_num(d: &[u8], t: u8, o: usize) -> Option<f64> {
    Some(match t {
        0x0c => f64::from_le_bytes(d[o..o + 8].try_into().unwrap()),
        0x0d => f32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as f64,
        0x10 => i64::from_le_bytes(d[o..o + 8].try_into().unwrap()) as f64,
        0x11 => u64::from_le_bytes(d[o..o + 8].try_into().unwrap()) as f64,
        0x0e => i32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as f64,
        0x0f => u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as f64,
        _ => return None,
    })
}

fn pon_num(d: &mut [u8], t: u8, o: usize, v: f64) -> Res<()> {
    match t {
        0x0c => d[o..o + 8].copy_from_slice(&v.to_le_bytes()),
        0x0d => d[o..o + 4].copy_from_slice(&(v as f32).to_le_bytes()),
        0x10 => d[o..o + 8].copy_from_slice(&(v as i64).to_le_bytes()),
        0x11 => d[o..o + 8].copy_from_slice(&(v as u64).to_le_bytes()),
        0x0e => { if v.abs() > i32::MAX as f64 { return Err("un valor no cabe en un entero de 32 bits".into()); } d[o..o + 4].copy_from_slice(&(v as i32).to_le_bytes()) }
        0x0f => { if v < 0.0 || v > u32::MAX as f64 { return Err("un valor no cabe en un entero de 32 bits".into()); } d[o..o + 4].copy_from_slice(&(v as u32).to_le_bytes()) }
        _ => return Err(format!("tipo de campo {t:#04x} que no se sabe escribir")),
    }
    Ok(())
}

fn es_entidad(rc: &Rec, capas: &HashSet<Guid>) -> bool { rc.cls != CLASE_CAPA && rc.cls != CLASE_BLOQUE && capas.contains(&rc.lguid) }

fn buscar(s: &[u8], p: &[u8]) -> Option<usize> { s.windows(p.len()).position(|w| w == p) }

/// Arrays de un objeto: recorre sus miembros (y los de sus objetos anidados) y devuelve (id, nº de elementos).
/// None si hay algo que no se sabe recorrer.
fn arrays_de(dec: &[u8], ini: usize, fin: usize) -> Option<Vec<(i32, usize)>> {
    let r = duf::R { b: &dec[..fin] };
    let mut o = ini;
    if r.u8(o).ok()? != 0x12 { return None; }
    o += 1;
    if r.u32(o).ok()? == 0 { o += 4; }
    o += 4;
    let mut out = Vec::new();
    fn miembros(r: &duf::R, mut o: usize, out: &mut Vec<(i32, usize)>, prof: u32) -> Option<usize> {
        if prof > 16 { return None; }
        loop {
            let tag = r.u8(o).ok()?;
            o += 1;
            if tag == 0x02 { return Some(o); }
            let id = r.i32(o).ok()?;
            o += 4;
            match tag {
                0x06 => { out.push((id, r.i32(o).ok()?.max(0) as usize)); o = r.skip(tag, o).ok()?; }
                0x12 => { o = miembros(r, o + 8, out, prof + 1)?; }
                _ => { o = r.skip(tag, o).ok()?; }
            }
        }
    }
    let f = miembros(&r, o, &mut out, 0)?;
    if f != fin { return None; }
    Some(out)
}

/* --------------------------------------- comprobación del original --------------------------------------- */

#[derive(Clone, Copy, PartialEq)]
enum Trozo { Obj, At }

/// Lo que se ha comprobado del fichero original.
pub struct Modelo {
    /// final del último objeto = principio de la cabecera del índice
    h0: usize,
    /// trozos del flujo en su orden: (registro, objeto o atributos)
    flujo: Vec<(usize, Trozo)>,
    /// para cada campo de la caja (1324…1329), qué coordenada es: 0..2 mínimos x,y,z; 3..5 máximos
    caja: Option<[usize; 6]>,
    capas: HashSet<Guid>,
    pub avisos: Vec<String>,
}

fn caja_de(v: &[f64]) -> [f64; 6] {
    let mut c = [f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in v.chunks_exact(3) { for a in 0..3 { c[a] = c[a].min(p[a]); c[3 + a] = c[3 + a].max(p[a]); } }
    c
}

pub fn comprueba(a: &Abierto) -> Res<Modelo> {
    let (dec, idx) = (&a.dec, &a.idx);
    let n = dec.len();
    let mut avisos = Vec::new();
    // 1. objetos y atributos seguidos desde 0, sin huecos ni solapes
    let mut tr: Vec<(usize, usize, usize, Trozo)> = Vec::with_capacity(idx.len() * 2);
    for (i, rc) in idx.iter().enumerate() {
        if campo(rc, ID_INI).is_none() || campo(rc, ID_FIN).is_none() { return Err(format!("el registro {i} del índice no tiene inicio y fin de objeto")); }
        let (s, e) = (rc.start as usize, rc.end as usize);
        if rc.start < 0 || s > e || e > n { return Err(format!("el registro {i} apunta fuera del fichero")); }
        tr.push((s, e, i, Trozo::Obj));
        if rc.has_attr {
            let (s, e) = (rc.attr_a as usize, rc.attr_b as usize);
            if rc.attr_a < 0 || s > e || e > n { return Err(format!("los atributos del registro {i} apuntan fuera del fichero")); }
            if e > s { tr.push((s, e, i, Trozo::At)); }
        }
    }
    tr.sort_by_key(|x| (x.0, x.1));
    let mut cur = 0usize;
    for &(s, e, i, _) in &tr {
        if s != cur { return Err(format!("los objetos no están seguidos: hay un {} en la posición {cur} (registro {i})", if s > cur { "hueco" } else { "solape" })); }
        cur = e;
    }
    let h0 = cur;
    if h0 > a.primero || a.primero > n - 100 { return Err("el índice no está donde se espera (después del último objeto y antes del trailer)".into()); }
    // 2. hash de cada objeto y de sus atributos = xxHash64 de sus bytes
    let (mut tot, mut mal, mut tot_a, mut mal_a) = (0usize, 0usize, 0usize, 0usize);
    for rc in idx {
        if let Some((t, o)) = campo(rc, ID_HASH) {
            if tam_tipo(t) != Some(8) { return Err("el hash de objeto no es de 8 bytes".into()); }
            tot += 1;
            if dec[o..o + 8] != xxh64(&dec[rc.start as usize..rc.end as usize], 0).to_le_bytes() { mal += 1; }
        }
        if let (Some((t, o)), true) = (campo(rc, ID_HASH_AT), rc.has_attr) {
            if tam_tipo(t) != Some(8) { return Err("el hash de atributos no es de 8 bytes".into()); }
            tot_a += 1;
            if dec[o..o + 8] != xxh64(&dec[rc.attr_a as usize..rc.attr_b as usize], 0).to_le_bytes() { mal_a += 1; }
        }
    }
    if tot == 0 { return Err("los registros no tienen hash de objeto".into()); }
    if mal > 0 || mal_a > 0 { return Err(format!("{mal} de {tot} hashes de objeto y {mal_a} de {tot_a} de atributos no son xxHash64 de sus bytes: el formato no es el esperado")); }
    // 3. qué campo de la caja es cada coordenada (se deduce de los propios sólidos)
    let mut cand = [[true; 6]; 6];
    let mut vistos = 0;
    for rc in idx.iter().filter(|rc| rc.cls == CLASE_SOLIDO) {
        let campos: Vec<(u8, usize)> = ID_CAJA.iter().filter_map(|&id| campo(rc, id)).collect();
        if campos.len() != 6 { continue; }
        let Some(ar) = duf::arrays(dec, rc) else { continue };
        let c = caja_de(&duf::vertices(dec, &ar));
        for (j, &(t, o)) in campos.iter().enumerate() {
            let Some(v) = lee_num(dec, t, o) else { cand[j] = [false; 6]; continue };
            let tol = if t == 0x0d { 1e-6 * (1.0 + v.abs()) + 1e-3 } else { 1e-6 * (1.0 + v.abs()) };
            for k in 0..6 { if (v - c[k]).abs() > tol { cand[j][k] = false; } }
        }
        vistos += 1;
        if vistos >= 2000 { break; }
    }
    let caja = if vistos == 0 { None } else {
        let m: Vec<Option<usize>> = cand.iter().map(|c| c.iter().position(|&x| x)).collect();
        if m.iter().all(|x| x.is_some()) { Some([m[0].unwrap(), m[1].unwrap(), m[2].unwrap(), m[3].unwrap(), m[4].unwrap(), m[5].unwrap()]) } else {
            avisos.push("no se ha podido deducir la caja de los sólidos: no se reducirá ninguno en el .duf".into());
            None
        }
    };
    // 4. recuento de entidades de cada capa (solo aviso)
    let capas: HashSet<Guid> = idx.iter().filter(|rc| rc.cls == CLASE_CAPA).map(|rc| rc.guid).collect();
    let mut por: HashMap<Guid, i64> = HashMap::new();
    for rc in idx { if es_entidad(rc, &capas) { *por.entry(rc.lguid).or_default() += 1; } }
    let mut distintas = 0;
    for rc in idx.iter().filter(|rc| rc.cls == CLASE_CAPA && rc.has_attr) {
        if let Ok(ps) = duf::dict_pos(dec, rc.attr_a as usize) {
            if let Some((_, t, o)) = ps.iter().find(|x| x.0 == "X_ENTITIES_COUNT") {
                if lee_num(dec, *t, *o).map(|v| v as i64) != Some(*por.get(&rc.guid).unwrap_or(&0)) { distintas += 1; }
            }
        }
    }
    if distintas > 0 { avisos.push(format!("en {distintas} capas X_ENTITIES_COUNT no coincide con las entidades del índice: se ajusta restando las que se quitan")); }
    Ok(Modelo { h0, flujo: tr.iter().map(|x| (x.2, x.3)).collect(), caja, capas, avisos })
}

/* --------------------------------------- escritura --------------------------------------- */

/// Malla nueva de un sólido, en coordenadas reales.
pub struct Nueva { pub p: Vec<f64>, pub f: Vec<i32> }

#[derive(Default)]
pub struct Resumen {
    pub entidades_quitadas: usize,
    pub solidos_reducidos: usize,
    pub solidos_sin_reducir: usize,
    pub tri_antes: u64,
    pub tri_despues: u64,
    pub bytes_plano: usize,
    pub parches: Vec<String>,
    pub avisos: Vec<String>,
}

fn area(p: &[f64], f: &[i32]) -> f64 { crate::nucleo::superficie(p, f) }

fn sustituye_valor(b: &mut [u8], de: i64, a: i64, ancho: usize, nombre: &str, zona: &str, ini: usize, parches: &mut Vec<String>) {
    if de == a { return; }
    let mut i = 0;
    while i + ancho <= b.len() {
        let v = if ancho == 8 { i64::from_le_bytes(b[i..i + 8].try_into().unwrap()) } else { i32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as i64 };
        if v == de {
            if ancho == 8 { b[i..i + 8].copy_from_slice(&a.to_le_bytes()); } else { b[i..i + 4].copy_from_slice(&(a as i32).to_le_bytes()); }
            parches.push(format!("{zona} +{}: {nombre} {de} → {a}", ini + i));
            i += ancho;
        } else {
            i += 1;
        }
    }
}

/// Escribe la copia (sin comprimir). `marcadas`: capas que se quedan. `nuevas`: mallas reducidas por GUID.
pub fn escribe(a: &Abierto, m: &Modelo, marcadas: &HashSet<Guid>, nuevas: &HashMap<Guid, Nueva>) -> Res<(Vec<u8>, Resumen)> {
    let (dec, idx) = (&a.dec, &a.idx);
    let n = dec.len();
    let mut res = Resumen { avisos: m.avisos.clone(), ..Default::default() };
    let queda: Vec<bool> = idx.iter().map(|rc| !es_entidad(rc, &m.capas) || marcadas.contains(&rc.lguid)).collect();
    // entidades que se quitan de cada capa
    let mut quitadas: HashMap<Guid, i64> = HashMap::new();
    for (i, rc) in idx.iter().enumerate() { if !queda[i] { *quitadas.entry(rc.lguid).or_default() += 1; res.entidades_quitadas += 1; } }
    let mut out: Vec<u8> = Vec::with_capacity(n / 2);
    // posiciones nuevas de cada registro y caja nueva si se ha reducido
    let mut pos = vec![(0usize, 0usize, 0usize, 0usize); idx.len()];
    let mut caja_nueva: HashMap<usize, [f64; 6]> = HashMap::new();
    for &(i, t) in &m.flujo {
        if !queda[i] { continue; }
        let rc = &idx[i];
        match t {
            Trozo::Obj => {
                let ini = out.len();
                let (s, e) = (rc.start as usize, rc.end as usize);
                let mut hecho = false;
                if rc.cls == CLASE_SOLIDO {
                    if let (Some(nv), Some(caja)) = (nuevas.get(&rc.guid), m.caja) {
                        match reconstruye(dec, rc, nv) {
                            Ok((obj, tri0)) => {
                                out.extend_from_slice(&obj);
                                let c = caja_de(&nv.p);
                                caja_nueva.insert(i, [c[caja[0]], c[caja[1]], c[caja[2]], c[caja[3]], c[caja[4]], c[caja[5]]]);
                                res.solidos_reducidos += 1;
                                res.tri_antes += tri0 as u64;
                                res.tri_despues += (nv.f.len() / 3) as u64;
                                hecho = true;
                            }
                            Err(_) => res.solidos_sin_reducir += 1,
                        }
                    }
                }
                if !hecho { out.extend_from_slice(&dec[s..e]); }
                pos[i].0 = ini;
                pos[i].1 = out.len();
            }
            Trozo::At => {
                let ini = out.len();
                let (s, e) = (rc.attr_a as usize, rc.attr_b as usize);
                out.extend_from_slice(&dec[s..e]);
                // capa: X_ENTITIES_COUNT menos las entidades que se quitan
                if rc.cls == CLASE_CAPA {
                    if let Some(&q) = quitadas.get(&rc.guid) {
                        if let Some((_, tt, o)) = duf::dict_pos(dec, s)?.into_iter().find(|x| x.0 == "X_ENTITIES_COUNT") {
                            let v = lee_num(dec, tt, o).ok_or("X_ENTITIES_COUNT de un tipo que no se sabe leer")?;
                            pon_num(&mut out, tt, ini + (o - s), (v - q as f64).max(0.0))?;
                        }
                    }
                }
                pos[i].2 = ini;
                pos[i].3 = out.len();
            }
        }
    }
    if out.len() > i32::MAX as usize && idx.iter().any(|rc| matches!(campo(rc, ID_INI), Some((0x0e | 0x0f, _)))) { return Err("la copia es demasiado grande para el formato de sus posiciones".into()); }
    // cabecera del índice y registros
    let h0n = out.len();
    out.extend_from_slice(&dec[m.h0..a.primero]);
    let primero_n = out.len();
    let mut nreg = 0i64;
    for (i, rc) in idx.iter().enumerate() {
        if !queda[i] { continue; }
        nreg += 1;
        let r0 = out.len();
        out.extend_from_slice(&dec[rc.r0..rc.r1]);
        let (ps, pe, pa, pb) = pos[i];
        for &(id, t, o) in &rc.campos {
            let x = r0 + (o - rc.r0);
            match id {
                ID_INI => pon_num(&mut out, t, x, ps as f64)?,
                ID_FIN => pon_num(&mut out, t, x, pe as f64)?,
                ID_AT_INI if rc.has_attr => pon_num(&mut out, t, x, pa as f64)?,
                ID_AT_FIN if rc.has_attr => pon_num(&mut out, t, x, pb as f64)?,
                ID_HASH => { let h = xxh64(&out[ps..pe], 0); out[x..x + 8].copy_from_slice(&h.to_le_bytes()); }
                ID_HASH_AT if rc.has_attr => { let h = xxh64(&out[pa..pb], 0); out[x..x + 8].copy_from_slice(&h.to_le_bytes()); }
                id if ID_CAJA.contains(&id) => {
                    if let Some(c) = caja_nueva.get(&i) { pon_num(&mut out, t, x, c[ID_CAJA.iter().position(|&k| k == id).unwrap()])?; }
                }
                _ => {}
            }
        }
    }
    let fin_n = out.len();
    out.extend_from_slice(&dec[n - 100..]);
    let total_n = out.len();
    // cabecera y trailer: posiciones y número de registros
    let mut cab = out[h0n..primero_n].to_vec();
    let mut trl = out[fin_n..].to_vec();
    for (zona, b, ini) in [("cabecera del índice", &mut cab, h0n), ("trailer", &mut trl, fin_n)] {
        for (de, aa, nom) in [(m.h0 as i64, h0n as i64, "inicio del índice"), (a.primero as i64, primero_n as i64, "primer registro"), ((n - 100) as i64, fin_n as i64, "fin del índice"), (n as i64, total_n as i64, "tamaño")] {
            sustituye_valor(b, de, aa, 8, nom, zona, ini, &mut res.parches);
        }
        sustituye_valor(b, idx.len() as i64, nreg, 8, "nº de registros (64 bits)", zona, ini, &mut res.parches);
        sustituye_valor(b, idx.len() as i64, nreg, 4, "nº de registros (32 bits)", zona, ini, &mut res.parches);
    }
    out[h0n..primero_n].copy_from_slice(&cab);
    out[fin_n..].copy_from_slice(&trl);
    // ¿la cabecera o el trailer guardan un hash de alguna parte del fichero? Si es así, se rehace.
    let rangos_o = [(a.primero, n - 100), (m.h0, n - 100), (m.h0, a.primero), (0, m.h0), (0, n - 100), (0, a.primero)];
    let rangos_n = [(primero_n, fin_n), (h0n, fin_n), (h0n, primero_n), (0, h0n), (0, fin_n), (0, primero_n)];
    let hs: Vec<u64> = rangos_o.iter().map(|&(x, y)| xxh64(&dec[x..y], 0)).collect();
    for (zona, ini_o, fin_o, ini_n) in [("cabecera del índice", m.h0, a.primero, h0n), ("trailer", n - 100, n, fin_n)] {
        for k in 0..(fin_o - ini_o).saturating_sub(7) {
            let v = l64(dec, ini_o + k);
            if let Some(j) = hs.iter().position(|&h| h == v) {
                let (x, y) = rangos_n[j];
                if ini_n + k >= x && ini_n + k < y { continue; } // el hash no puede cubrirse a sí mismo
                let h = xxh64(&out[x..y], 0);
                out[ini_n + k..ini_n + k + 8].copy_from_slice(&h.to_le_bytes());
                res.parches.push(format!("{zona} +{k}: hash de [{x}, {y})"));
            }
        }
    }
    res.bytes_plano = out.len();
    Ok((out, res))
}

/// Objeto de un sólido con los arrays nuevos, el área exacta y el volumen escalado. Devuelve también los triángulos que tenía.
fn reconstruye(dec: &[u8], rc: &Rec, nv: &Nueva) -> Res<(Vec<u8>, usize)> {
    let (s, e) = (rc.start as usize, rc.end as usize);
    let ar = duf::arrays(dec, rc).ok_or("sin arrays")?;
    let tris0 = duf::triangula(dec, &ar).ok_or("caras mal")?;
    let v0 = duf::vertices(dec, &ar);
    // no se toca si tiene otros arrays que dependan del número de vértices o caras
    let lista = arrays_de(dec, s, e).ok_or("estructura que no se sabe recorrer")?;
    if !lista.iter().any(|x| x.0 == ID_CARAS) || !lista.iter().any(|x| x.0 == ID_VERTICES) { return Err("arrays en otro sitio".into()); }
    let dep = [ar.nv, ar.nf, tris0.len() / 3];
    if lista.iter().any(|&(id, c)| id != ID_CARAS && id != ID_VERTICES && c > 3 && dep.contains(&c)) { return Err("arrays que dependen de la malla".into()); }
    if nv.f.is_empty() || nv.p.len() / 3 > i32::MAX as usize - 1 { return Err("malla vacía".into()); }
    let mut obj = dec[s..e].to_vec();
    // área y volumen (mismo tamaño: se cambian en su sitio)
    if let Some(k) = buscar(&obj, &AREA) { obj[k + 5..k + 13].copy_from_slice(&area(&nv.p, &nv.f).to_le_bytes()); }
    if let Some(k) = buscar(&obj, &VOLUMEN) {
        let old = f64::from_le_bytes(obj[k + 5..k + 13].try_into().unwrap());
        let (va, vn) = (crate::nucleo::volumen(&v0, &tris0), crate::nucleo::volumen(&nv.p, &nv.f));
        let x = if va > 0.0 { old * vn / va } else { old };
        obj[k + 5..k + 13].copy_from_slice(&x.to_le_bytes());
    }
    // arrays nuevos: caras a,b,c,a,-1 base 1 y vértices (3 doubles)
    let mut caras = Vec::with_capacity(10 + nv.f.len() / 3 * 20);
    caras.extend_from_slice(&dec[ar.fa..ar.fa + 5]);
    caras.extend_from_slice(&((nv.f.len() / 3 * 5) as i32).to_le_bytes());
    caras.push(dec[ar.fa + 9]);
    for t in nv.f.chunks_exact(3) { for x in [t[0] + 1, t[1] + 1, t[2] + 1, t[0] + 1, -1] { caras.extend_from_slice(&x.to_le_bytes()); } }
    let mut verts = Vec::with_capacity(10 + nv.p.len() * 8);
    verts.extend_from_slice(&dec[ar.va..ar.va + 5]);
    verts.extend_from_slice(&((nv.p.len() / 3) as i32).to_le_bytes());
    verts.push(dec[ar.va + 9]);
    for x in &nv.p { verts.extend_from_slice(&x.to_le_bytes()); }
    let mut cambios = vec![(ar.fa - s, ar.fd + 4 * ar.nf - s, caras), (ar.va - s, ar.vd + 24 * ar.nv - s, verts)];
    cambios.sort_by_key(|x| std::cmp::Reverse(x.0));
    if cambios[1].1 > cambios[0].0 { return Err("arrays solapados".into()); }
    for (x, y, b) in cambios { obj.splice(x..y, b); }
    Ok((obj, tris0.len() / 3))
}

/// Comprueba la copia ya comprimida: se abre de nuevo, se comprueba su formato y se compara con lo esperado.
pub fn verifica(orig: &Abierto, m: &Modelo, comprimido: &[u8], marcadas: &HashSet<Guid>, res: &Resumen) -> Res<()> {
    let b = duf::abrir(comprimido).map_err(|e| format!("la copia no se puede volver a abrir: {e}"))?;
    let m2 = comprueba(&b).map_err(|e| format!("la copia no supera la comprobación: {e}"))?;
    let esperados: Vec<&Rec> = orig.idx.iter().filter(|rc| !es_entidad(rc, &m.capas) || marcadas.contains(&rc.lguid)).collect();
    if b.idx.len() != esperados.len() { return Err(format!("la copia tiene {} registros y debería tener {}", b.idx.len(), esperados.len())); }
    let (mut reducidos, mut iguales) = (0usize, 0usize);
    for (x, y) in esperados.iter().zip(b.idx.iter()) {
        if x.guid != y.guid || x.cls != y.cls || x.lguid != y.lguid { return Err("la copia no tiene los registros en el mismo orden".into()); }
        let (o1, o2) = (&orig.dec[x.start as usize..x.end as usize], &b.dec[y.start as usize..y.end as usize]);
        if o1 == o2 { iguales += 1; } else if x.cls == CLASE_SOLIDO {
            let ar = duf::arrays(&b.dec, y).ok_or("un sólido reducido no tiene sus arrays")?;
            duf::triangula(&b.dec, &ar).ok_or("un sólido reducido tiene las caras mal")?;
            reducidos += 1;
        } else {
            return Err(format!("un objeto de clase {} ha cambiado y no debía", x.cls));
        }
        if x.has_attr && x.cls != CLASE_CAPA && orig.dec[x.attr_a as usize..x.attr_b as usize] != b.dec[y.attr_a as usize..y.attr_b as usize] { return Err("han cambiado los atributos de una entidad".into()); }
    }
    if reducidos != res.solidos_reducidos { return Err(format!("se esperaban {} sólidos reducidos y hay {reducidos}", res.solidos_reducidos)); }
    let _ = (iguales, m2);
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn xxh64_conocidos() {
        assert_eq!(xxh64(b"", 0), 0xef46db3751d8e999);
        assert_eq!(xxh64(b"a", 0), 0xd24ec4f1a98c6e5b);
        assert_eq!(xxh64(b"abc", 0), 0x44bc2cf5ad770999);
        assert_eq!(xxh64(b"Nobody inspects the spammish repetition", 0), 0xfbcea83c8a378bf1);
        let v: Vec<u8> = (0..768).map(|i| (i % 256) as u8).collect();
        assert_eq!(xxh64(&v, 0), 0x8e03c838c596036f);
    }
}
