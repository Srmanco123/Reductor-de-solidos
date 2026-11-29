#!/usr/bin/env python3
"""Genera un .duf sintético con la estructura descrita en REDUCTOR_SOLIDOS.md (sección 3.4), para probar
el lector y la copia reducida. No es un fichero de Deswik: solo sigue el formato tal como lo entiende el Reductor.

Flujo descomprimido: [objeto][atributos]… · cabecera del índice (clase 1317) · registros (clase 1321) · trailer de
100 bytes (int64 inicio del índice, int64 primer registro). Hash de cada objeto = xxHash64 de sus bytes."""
import math, random, struct, sys
import xxhash

sys.path.insert(0, __import__('os').path.dirname(__import__('os').path.abspath(__file__)))
import genera_dxf


def crc32c(b):
    c = 0xFFFFFFFF
    for x in b:
        c ^= x
        for _ in range(8):
            c = (c >> 1) ^ 0x82F63B78 if c & 1 else c >> 1
    return c ^ 0xFFFFFFFF


def snappy_framed(plano):
    out = bytearray(b'\xff\x06\x00\x00sNaPpY')
    for i in range(0, len(plano), 65536):
        t = plano[i:i + 65536]
        c = crc32c(t)
        m = (((c >> 15) | (c << 17)) + 0xa282ead8) & 0xFFFFFFFF
        ln = len(t) + 4
        out += bytes([1, ln & 255, (ln >> 8) & 255, ln >> 16]) + struct.pack('<I', m) + t
    return bytes(out)


def obj(cls, miembros):
    return b'\x12' + b'\0\0\0\0' + struct.pack('<I', cls) + b''.join(miembros) + b'\x02'


def m_i64(i, v): return b'\x10' + struct.pack('<iq', i, v)
def m_u32(i, v): return b'\x0f' + struct.pack('<iI', i, v)
def m_f64(i, v): return b'\x0c' + struct.pack('<id', i, v)
def m_guid(i, g): return b'\x19' + struct.pack('<i', i) + g


def varint(n):
    o = bytearray()
    while True:
        b = n & 0x7f; n >>= 7
        if n: o.append(b | 0x80)
        else: o.append(b); return bytes(o)


def m_txt(i, s):
    b = s.encode('utf-8')
    return b'\x15' + struct.pack('<i', i) + varint(len(b)) + b


def dicc(pares):
    """diccionario de atributos 0x1F: clave → (tipo, valor)"""
    o = bytearray(b'\x1f' + b'\0\0\0\0' + struct.pack('<i', len(pares)))
    for k, v in pares:
        kb = k.encode('utf-8')
        o += varint(len(kb)) + kb
        if isinstance(v, str):
            vb = v.encode('utf-8'); o += b'\x15' + varint(len(vb)) + vb
        elif isinstance(v, float):
            o += b'\x0c' + struct.pack('<d', v)
        else:
            o += b'\x0e' + struct.pack('<i', v)
        o += b'\x02'
    return bytes(o)


def area_vol(vs, fs):
    a = v = 0.0
    c = [sum(p[k] for p in vs) / len(vs) for k in range(3)]
    for f in fs:
        p = [[vs[i][k] - c[k] for k in range(3)] for i in f]
        u = [p[1][k] - p[0][k] for k in range(3)]; w = [p[2][k] - p[0][k] for k in range(3)]
        cr = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]]
        a += math.sqrt(sum(x * x for x in cr)) / 2
        v += p[0][0] * (p[1][1] * p[2][2] - p[1][2] * p[2][1]) - p[0][1] * (p[1][0] * p[2][2] - p[1][2] * p[2][0]) + p[0][2] * (p[1][0] * p[2][1] - p[1][1] * p[2][0])
    return a, abs(v) / 6


def genera(ruta, mina='MGD', n_gal=20, n_cam=8, n_otros=15, seed=1):
    rnd = random.Random(seed)
    g = lambda: bytes(rnd.getrandbits(8) for _ in range(16))
    capas = [('SCHEDULER\\TASK SOLIDS', g()), ('SCHEDULER\\TASK POLYGONS', g()), ('DISEÑO\\RAMPAS', g()), ('_DW_SETTINGS', g())]
    ents = []   # (cls, guid, capa_guid, objeto, atributos, caja o None)
    por_capa = {c[1]: 0 for c in capas}
    k = 0
    for tipo, cuantos in (('Desarrollo', n_gal), ('Produccion', n_cam)):
        for i in range(cuantos):
            k += 1
            x, y, z = 101000 + rnd.random() * 800, 101500 + rnd.random() * 800, 300 + rnd.random() * 200
            vs, fs = (genera_dxf.elipsoide(x, y, z, 30 + rnd.random() * 40, 2.6, 2.6, 16, 0.04, rnd) if tipo == 'Desarrollo'
                      else genera_dxf.elipsoide(x, y, z, 12, 9, 14, 22, 0.03, rnd))
            caras = b''.join(struct.pack('<5i', a + 1, b + 1, c + 1, a + 1, -1) for a, b, c in fs)
            verts = b''.join(struct.pack('<3d', *v) for v in vs)
            ar, vol = area_vol(vs, fs)
            o = obj(206, [b'\x06' + struct.pack('<ii', 479, len(fs) * 5) + b'\x0e' + caras,
                          b'\x06' + struct.pack('<ii', 484, len(vs)) + b'\x1b' + verts,
                          m_f64(1402, ar), m_f64(1403, vol * 1.0003)])
            ident = f'{mina}_Z01_{300 + i}_{tipo}_CC_{k:08x}'
            at = dicc([('ID', ident), ('MINA', mina), ('Actividad', 'Producción' if tipo == 'Produccion' else 'Desarrollo'), ('CUTOFF', 54.0), ('Prioridad', k)])
            caja = [min(v[0] for v in vs), min(v[1] for v in vs), min(v[2] for v in vs), max(v[0] for v in vs), max(v[1] for v in vs), max(v[2] for v in vs)]
            ents.append((206, g(), capas[0][1], o, at, caja, ident)); por_capa[capas[0][1]] += 1
    for i in range(n_otros):      # polilíneas en otras capas
        cg = capas[1 + i % 2][1]
        pts = [(101000 + rnd.random() * 500, 101500 + rnd.random() * 500, 300.0) for _ in range(5)]
        o = obj(71, [b'\x06' + struct.pack('<ii', 0xF9, len(pts)) + b'\x1c\x00' + b''.join(struct.pack('<3d', *p) for p in pts)])
        ents.append((71, g(), cg, o, dicc([('ID', f'POL{i}')]), None, f'POL{i}')); por_capa[cg] += 1
    # flujo: capas, un objeto de ajustes sin capa y entidades
    flujo = []   # (cls, guid, capa_guid, objeto, atributos, caja, nombre)
    for nom, cg in capas:
        flujo.append((767, cg, None, obj(767, [m_u32(5000, 1)]), dicc([('X_ENTITIES_COUNT', por_capa[cg]), ('Color', 7)]), None, nom))
    flujo.append((1500, g(), None, obj(1500, [m_txt(5001, 'reglas de dependencias')]), b'', None, 'AJUSTES'))
    flujo += ents
    rnd.shuffle(flujo[5:])
    plano = bytearray()
    regs = []
    for cls, gu, cg, o, at, caja, nom in flujo:
        s = len(plano); plano += o; e = len(plano); plano += at; b = len(plano)
        mm = [m_u32(1334, cls), m_guid(1333, gu)]
        if cg: mm.append(m_guid(1335, cg))
        mm += [m_i64(1322, s), m_i64(1344, e)]
        if at: mm += [m_i64(1429, e), m_i64(1430, b)]
        if caja: mm += [m_f64(1324 + j, caja[j]) for j in range(6)]
        if cls == 767: mm.append(m_txt(1428, nom))
        mm.append(b'\x10' + struct.pack('<i', 1331) + struct.pack('<Q', xxhash.xxh64(bytes(plano[s:e])).intdigest()))
        if at: mm.append(b'\x10' + struct.pack('<i', 1431) + struct.pack('<Q', xxhash.xxh64(bytes(plano[e:b])).intdigest()))
        regs.append(obj(1321, mm))
    h0 = len(plano)
    plano += obj(1317, [m_u32(5002, len(regs)), m_i64(5003, 77)])
    primero = len(plano)
    for r in regs: plano += r
    fin = len(plano)
    plano += struct.pack('<qq', h0, primero) + struct.pack('<q', fin) + b'DESWIK-SINTETICO'.ljust(76, b'\0')
    assert len(plano) - fin == 100
    open(ruta, 'wb').write(snappy_framed(bytes(plano)))
    return {'solidos': n_gal + n_cam, 'polilineas': n_otros, 'registros': len(regs)}


if __name__ == '__main__':
    print(genera(sys.argv[1]))
