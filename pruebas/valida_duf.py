#!/usr/bin/env python3
"""Comprobación independiente (sin el código del Reductor) de un .duf: descomprime, recorre el índice y comprueba
que los objetos están seguidos, que cada hash es el xxHash64 de sus bytes y que las cajas cuadran con los vértices."""
import struct, sys
import xxhash


def desnappy(raw):
    assert raw[:10] == b'\xff\x06\x00\x00sNaPpY'
    out = bytearray(); o = 0
    while o + 4 <= len(raw):
        t = raw[o]; ln = raw[o + 1] | raw[o + 2] << 8 | raw[o + 3] << 16; c = raw[o + 4:o + 4 + ln]; o += 4 + ln
        if t == 1: out += c[4:]
        elif t == 0: out += bloque(c[4:])
    return bytes(out)


def bloque(s):
    n = sh = i = 0
    while True:
        b = s[i]; i += 1; n |= (b & 127) << sh; sh += 7
        if b < 128: break
    d = bytearray()
    while i < len(s):
        tag = s[i]
        if tag & 3 == 0:
            ln = tag >> 2; i += 1
            if ln >= 60:
                k = ln - 59; ln = int.from_bytes(s[i:i + k], 'little'); i += k
            ln += 1; d += s[i:i + ln]; i += ln; continue
        if tag & 3 == 1: l = 4 + ((tag >> 2) & 7); off = ((tag >> 5) << 8) | s[i + 1]; i += 2
        elif tag & 3 == 2: l = 1 + (tag >> 2); off = int.from_bytes(s[i + 1:i + 3], 'little'); i += 3
        else: l = 1 + (tag >> 2); off = int.from_bytes(s[i + 1:i + 5], 'little'); i += 5
        for _ in range(l): d.append(d[-off])
    assert len(d) == n
    return bytes(d)


def registros(d):
    o = struct.unpack_from('<q', d, len(d) - 92)[0]
    regs = []
    while o < len(d) - 100 and d[o] == 0x12:
        o += 1
        if struct.unpack_from('<I', d, o)[0] == 0: o += 4
        o += 4
        r = {}
        while d[o] != 2:
            tag = d[o]; idc = struct.unpack_from('<i', d, o + 1)[0]; o += 5
            if tag in (0x10, 0x11): r[idc] = struct.unpack_from('<q', d, o)[0]; r[(idc, 'raw')] = d[o:o + 8]; o += 8
            elif tag == 0x0c: r[idc] = struct.unpack_from('<d', d, o)[0]; o += 8
            elif tag == 0x0f: r[idc] = struct.unpack_from('<I', d, o)[0]; o += 4
            elif tag == 0x19: r[idc] = d[o:o + 16]; o += 16
            elif tag == 0x15:
                n = sh = 0
                while True:
                    b = d[o]; o += 1; n |= (b & 127) << sh; sh += 7
                    if b < 128: break
                r[idc] = d[o:o + n].decode('utf-8'); o += n
            else: raise ValueError(f'tipo {tag:#x}')
        o += 1
        regs.append(r)
    return regs


def malla(d, r):
    blk = d[r[1322]:r[1344]]
    fa = blk.index(b'\x06\xdf\x01\x00\x00'); va = blk.index(b'\x06\xe4\x01\x00\x00')
    nf = struct.unpack_from('<i', blk, fa + 5)[0]; nv = struct.unpack_from('<i', blk, va + 5)[0]
    caras = struct.unpack_from(f'<{nf}i', blk, fa + 10); vs = struct.unpack_from(f'<{3 * nv}d', blk, va + 10)
    return caras, [vs[3 * i:3 * i + 3] for i in range(nv)]


def valida(ruta):
    d = desnappy(open(ruta, 'rb').read())
    regs = registros(d)
    trozos = sorted([(r[1322], r[1344]) for r in regs] + [(r[1429], r[1430]) for r in regs if 1429 in r and r[1430] > r[1429]])
    cur = 0
    for a, b in trozos:
        assert a == cur, f'hueco o solape en {cur}'
        cur = b
    h0, primero = struct.unpack_from('<qq', d, len(d) - 100)
    assert h0 == cur and primero > h0, 'trailer mal'
    for r in regs:
        assert r[(1331, 'raw')] == struct.pack('<Q', xxhash.xxh64(d[r[1322]:r[1344]]).intdigest()), 'hash de objeto mal'
        if 1431 in r: assert r[(1431, 'raw')] == struct.pack('<Q', xxhash.xxh64(d[r[1429]:r[1430]]).intdigest()), 'hash de atributos mal'
        if r[1334] == 206:
            caras, vs = malla(d, r)
            assert all(c == -1 or 1 <= c <= len(vs) for c in caras)
            caja = [min(v[0] for v in vs), min(v[1] for v in vs), min(v[2] for v in vs), max(v[0] for v in vs), max(v[1] for v in vs), max(v[2] for v in vs)]
            assert all(abs(r[1324 + j] - caja[j]) < 1e-9 for j in range(6)), 'caja mal'
    return d, regs


if __name__ == '__main__':
    d, regs = valida(sys.argv[1])
    print('correcto:', len(regs), 'registros')
