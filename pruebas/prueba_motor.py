#!/usr/bin/env python3
"""Pruebas de extremo a extremo del motor por su API (binario de Linux en modo --servidor).
Uso: python3 prueba_motor.py ../motor/target/release/Reductor_solidos"""
import json, math, os, random, sqlite3, struct, subprocess, sys, tempfile, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from api import Motor
import genera_dxf

exe = sys.argv[1]
T = tempfile.mkdtemp(prefix='reductor_')
proc = subprocess.Popen([exe, '--servidor'], stdout=subprocess.PIPE, text=True)
m = Motor(proc.stdout.readline().strip())
fallos = []


def comprueba(cond, txt):
    print(('  ok   ' if cond else '  FALLO ') + txt)
    if not cond:
        fallos.append(txt)


def lee_json(ruta):
    J = json.load(open(ruta))
    out = {}
    for s in (J['solidos'] if J['tipo'] == 'LOM_SOLIDOS' else [dict(id='TOPO', v=J['v'], f=J['f'])]):
        P = [tuple(J['origen'][a] + s['v'][3 * i + a] * J['paso'] for a in range(3)) for i in range(len(s['v']) // 3)]
        out[s['id']] = (P, s['f'])
    return J, out


try:
    # ---------- 1. sólidos DXF y sólidos repetidos en dos ficheros ----------
    print('1. DXF con ID y sustitución de repetidos')
    dxf1, dxf2 = os.path.join(T, 'LOM_MGD.dxf'), os.path.join(T, 'LOM_MGD_v2.dxf')
    genera_dxf.escribe(dxf1, 'MGD', 30, 10, seed=1)
    genera_dxf.escribe(dxf2, 'MGD', 32, 10, seed=2)       # los 30 primeros ID coinciden con los de `a`
    m('anade', ruta=dxf1)
    e = m.espera()
    g = e['grupos'][0]
    comprueba(g['ids'] == 40 and g['sustituidos'] == 0, f"un fichero: {g['ids']} sólidos")
    comprueba(g['est']['poco']['sol'] == 30 and g['est']['denso']['sol'] == 10, 'clasificación automática: 30 galerías y 10 cámaras')
    m('anade', ruta=dxf2)
    e = m.espera()
    g = e['grupos'][0]
    comprueba(len(e['grupos']) == 1 and g['ids'] == 52 and g['sustituidos'] == 30, f"dos ficheros: {g['ids']} sólidos, {g['sustituidos']} sustituidos por los del más reciente")
    r = m('exporta', clave=g['clave'], formatos='json', dir=os.path.join(T, 'sal'))
    J, S = lee_json(r['salidas'][0]['ruta'])
    comprueba(J['paso'] == 0.001 and J['n'] == 52 and len(S) == 52, 'JSON: paso 1 mm y un sólido por ID, sin duplicados')
    comprueba(all(isinstance(x, int) for x in J['origen']) and J['origen'][0] > 100000, f"JSON: origen real {J['origen']}")
    for f in e['fuentes']:
        m('quita', id=f['id'])

    # ---------- 1b. DXF de varios bloques: lectura en paralelo ----------
    print('1b. DXF grande (varios bloques de 32 MB): lectura en paralelo')
    big = os.path.join(T, 'topo_GRANDE.dxf')
    rnd = random.Random(9)
    # malla de terreno de 600 x 600 vértices (sin vértices repetidos: ninguna cara se pierde al soldar)
    N = 600
    vs = [(103000 + i + 0.3 * rnd.random(), 104000 + j + 0.3 * rnd.random(), 250 + 5 * math.sin(i / 30) * math.cos(j / 40)) for i in range(N) for j in range(N)]
    fs = [f for i in range(N - 1) for j in range(N - 1) for f in ((i * N + j, i * N + j + 1, (i + 1) * N + j + 1), (i * N + j, (i + 1) * N + j + 1, (i + 1) * N + j))]
    with open(big, 'w', newline='\r\n') as fh:
        fh.write('0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n')
        fh.write(f'0\nPOLYLINE\n8\nTOPO\n66\n1\n70\n64\n71\n{len(vs)}\n72\n{len(fs)}\n')
        for v in vs: fh.write(f'0\nVERTEX\n8\nTOPO\n10\n{v[0]:.4f}\n20\n{v[1]:.4f}\n30\n{v[2]:.4f}\n70\n192\n')
        for f in fs: fh.write(f'0\nVERTEX\n8\nTOPO\n10\n0.0\n20\n0.0\n30\n0.0\n70\n128\n71\n{f[0] + 1}\n72\n{f[1] + 1}\n73\n{f[2] + 1}\n')
        fh.write('0\nSEQEND\n')
        for k in range(2000):   # 3DFACE sueltas lejos de la malla
            x, y = 105000 + 3 * (k % 40), 106000 + 3 * (k // 40)
            fh.write(f'0\n3DFACE\n8\nSUELTAS\n10\n{x}\n20\n{y}\n30\n100\n11\n{x + 2}\n21\n{y}\n31\n100\n12\n{x}\n22\n{y + 2}\n32\n100\n13\n{x}\n23\n{y + 2}\n33\n100\n')
        fh.write('0\nENDSEC\n0\nEOF\n')
    tam = os.path.getsize(big)
    t0 = time.time()
    m('anade', ruta=big)
    e = m.espera(seg=1200)
    f = [x for x in e['fuentes'] if x['nombre'] == 'topo_GRANDE.dxf'][0]
    comprueba(tam > 64 << 20 and f['estado'] == 'listo' and f['triOrig'] == len(fs) + 2000, f"{tam / 1e6:.0f} MB leídos en {time.time() - t0:.1f} s: {f['triOrig']} de {len(fs) + 2000} triángulos")
    m('quita', id=f['id'])

    # ---------- 2. .tridb de Micromine ----------
    print('2. .tridb')
    t = os.path.join(T, 'solidos.tridb')
    db = sqlite3.connect(t)
    db.executescript('create table GeneralInformation(ID integer primary key, Name text);create table Geometry(ID integer primary key, Geometry blob);'
                     'create table UserAttributeDefinition(ID integer primary key, Name text);create table UserAttributeValue(TriangulationID integer, AttributeID integer, ValueText text, ValueInteger integer, ValueReal real);')
    db.execute("insert into UserAttributeDefinition values(1,'ID')")
    db.execute("insert into UserAttributeDefinition values(2,'Mina')")
    rnd = random.Random(5)
    cajas = {}
    for k in range(1, 13):
        vs, fs = genera_dxf.elipsoide(5000 + 60 * k, 7000, 100, 9, 6, 7, 40, 0.02, rnd)   # 6 400 caras: el BLOB ocupa varias páginas
        blob = b'\0' * 8
        for marca, datos in ((1, struct.pack(f'<{len(vs)}d', *[v[0] for v in vs])), (2, struct.pack(f'<{len(vs)}d', *[v[1] for v in vs])), (3, struct.pack(f'<{len(vs)}d', *[v[2] for v in vs])), (4, struct.pack(f'<{len(fs) * 3}i', *[i for f in fs for i in f]))):
            blob += struct.pack('<qq', len(datos), marca) + datos
        db.execute('insert into Geometry values(?,?)', (k, blob))
        db.execute('insert into GeneralInformation values(?,?)', (k, f'malla {k}'))
        db.execute('insert into UserAttributeValue values(?,?,?,?,?)', (k, 1, f'SOT_Z01_{k}_Produccion', None, None))
        db.execute('insert into UserAttributeValue values(?,?,?,?,?)', (k, 2, 'SOT', None, None))
        cajas[f'SOT_Z01_{k}_Produccion'] = [min(v[a] for v in vs) for a in range(3)]
    db.commit(); db.close()
    m('anade', ruta=t)
    e = m.espera()
    f = e['fuentes'][0]
    comprueba(f['estado'] == 'listo' and f['mina'] == 'SOT' and f['nPiezas'] == 12 and 12 * 6200 < f['triOrig'] <= 12 * 6400, f"leído: {f['nPiezas']} sólidos, {f['triOrig']} tri, mina {f['mina']} {f['error']}")
    r = m('exporta', clave=e['grupos'][0]['clave'], formatos='json', dir=os.path.join(T, 'sal'))
    J, S = lee_json(r['salidas'][0]['ruta'])
    peor = max(abs(min(p[a] for p in S[k][0]) - cajas[k][a]) for k in cajas for a in range(3))
    comprueba(set(S) == set(cajas) and peor < 0.6, f'coordenadas en su sitio (mayor diferencia de caja {peor:.3f} m)')
    m('quita', id=f['id'])

    # ---------- 3. topografía: trozos que comparten borde ----------
    print('3. Topografía en trozos (sin ID)')
    t = os.path.join(T, 'topo_MGD.dxf')
    rnd = random.Random(3)
    vs, fs = genera_dxf.elipsoide(101000, 101500, 300, 40, 25, 18, 60, 0.01, rnd)
    with open(t, 'w', newline='\r\n') as fh:
        fh.write('0\nSECTION\n2\nENTITIES\n')
        for trozo in range(8):       # ocho trozos por octante, como las POLYFACE partidas de Deswik
            cs = [f for f in fs if sum(((sum(vs[i][a] for i in f) / 3 > (101000, 101500, 300)[a]) << a) for a in range(3)) == trozo]
            usados = sorted({i for f in cs for i in f}); pos = {i: k + 1 for k, i in enumerate(usados)}
            fh.write(f'0\nPOLYLINE\n8\nTOPO\n66\n1\n70\n64\n71\n{len(usados)}\n72\n{len(cs)}\n')
            for i in usados:
                fh.write(f'0\nVERTEX\n8\nTOPO\n10\n{vs[i][0]:.4f}\n20\n{vs[i][1]:.4f}\n30\n{vs[i][2]:.4f}\n70\n192\n')
            for f in cs:
                fh.write(f'0\nVERTEX\n8\nTOPO\n70\n128\n71\n{pos[f[0]]}\n72\n{pos[f[1]]}\n73\n{pos[f[2]]}\n')
            fh.write('0\nSEQEND\n')
        fh.write('0\nENDSEC\n0\nEOF\n')
    m('anade', ruta=t)
    e = m.espera(errTopo=0.5)
    f, g = e['fuentes'][0], e['grupos'][0]
    comprueba(f['tipo'] == 'topo' and g['tipo'] == 'topo' and g['salida'] == 'topo_MGD.json', f"detectado como topografía ({f['nPiezas']} piezas) → {g['salida']}")
    r = m('exporta', clave=g['clave'], formatos='json', dir=os.path.join(T, 'sal'), errTopo=0.5)
    J, S = lee_json(r['salidas'][0]['ruta'])
    P, F = S['TOPO']
    comprueba(J['tipo'] == 'LOM_TOPO' and len(F) // 3 < 0.8 * g['triOrig'], f"reducida: {g['triOrig']} → {len(F) // 3} tri")
    # sin grietas: cosiendo los vértices a 1 mm, ninguna arista queda con una sola cara
    clave = {}; idx = [clave.setdefault(tuple(round(c, 3) for c in p), len(clave)) for p in P]
    ar = {}
    for k in range(0, len(F), 3):
        tr = [idx[F[k]], idx[F[k + 1]], idx[F[k + 2]]]
        for a in range(3):
            x = tuple(sorted((tr[a], tr[(a + 1) % 3])))
            ar[x] = ar.get(x, 0) + 1
    sueltas = sum(1 for v in ar.values() if v == 1)
    comprueba(sueltas == 0, f'los trozos siguen cosidos tras reducir (aristas abiertas: {sueltas})')
    m('quita', id=f['id'])

    # ---------- 3b. topografía con galerías y cámaras ----------
    print('3b. Topografía: cámaras y galerías por el ancho del hueco')
    def caja(o, s, n):
        P, F = [], []
        for eje in range(3):
            for lado in (0, 1):
                u, v = (eje + 1) % 3, (eje + 2) % 3
                b = len(P)
                for i in range(n + 1):
                    for j in range(n + 1):
                        q = [0, 0, 0]; q[eje] = o[eje] + lado * s[eje]; q[u] = o[u] + s[u] * i / n; q[v] = o[v] + s[v] * j / n
                        P.append(q)
                k = lambda a, c: b + a * (n + 1) + c
                for i in range(n):
                    for j in range(n):
                        if lado == 0: F += [(k(i, j), k(i, j + 1), k(i + 1, j + 1)), (k(i, j), k(i + 1, j + 1), k(i + 1, j))]
                        else: F += [(k(i, j), k(i + 1, j + 1), k(i, j + 1)), (k(i, j), k(i + 1, j), k(i + 1, j + 1))]
        return P, F
    t2 = os.path.join(T, 'topo_ATE.dxf')
    with open(t2, 'w', newline='\r\n') as fh:
        fh.write('0\nSECTION\n2\nENTITIES\n')
        for o, s in (((102000, 103000, 200), (5, 200, 5)), ((102100, 103000, 200), (15, 30, 25)), ((102000, 103300, 200), (200, 5, 5))):
            P, F = caja(o, s, 30)
            fh.write(f'0\nPOLYLINE\n8\nTOPO\n66\n1\n70\n64\n71\n{len(P)}\n72\n{len(F)}\n')
            for p in P: fh.write(f'0\nVERTEX\n8\nTOPO\n10\n{p[0]:.4f}\n20\n{p[1]:.4f}\n30\n{p[2]:.4f}\n70\n192\n')
            for f in F: fh.write(f'0\nVERTEX\n8\nTOPO\n70\n128\n71\n{f[0] + 1}\n72\n{f[1] + 1}\n73\n{f[2] + 1}\n')
            fh.write('0\nSEQEND\n')
        fh.write('0\nENDSEC\n0\nEOF\n')
    m('anade', ruta=t2)
    e = m.espera()
    g = [x for x in e['grupos'] if x['mina'] == 'ATE'][0]
    comprueba(5 < g['corteAuto'] < 15, f"límite automático entre galerías (5 m) y cámaras (15 m): {g['corteAuto']:.1f} m")
    comprueba(g['est']['denso']['triOrig'] > 0 and g['est']['poco']['triOrig'] > 0, f"caras de cámara {g['est']['denso']['triOrig']} y de galería {g['est']['poco']['triOrig']}")
    b = m.cruda('malla', clave=g['clave'], cual='despues')
    n = int.from_bytes(b[:4], 'little'); meta = json.loads(b[4:4 + n])
    comprueba(any(p[3] for p in meta['piezas']) and not all(p[3] for p in meta['piezas']), 'el visor recibe piezas de las dos clases')
    e2 = m('estado', corteTopo=50)
    g2 = [x for x in e2['grupos'] if x['mina'] == 'ATE'][0]
    comprueba(g2['est']['denso']['triOrig'] == 0, 'con el límite de grosor a 50 m todo es galería')
    m('quita', id=[f for f in e['fuentes'] if f['nombre'] == 'topo_ATE.dxf'][0]['id'])

    # ---------- 3c. memoria llena: pre-reducción ----------
    print('3c. Memoria llena: pre-reducción')
    m('memoria', mb=1)
    m('anade', ruta=dxf1)
    e = m.espera()
    g = e['grupos'][0]
    comprueba(e['nivel'] > 0 and g['e0'] > 0, f"pre-reducido a {g['e0'] * 100:.0f} cm al no caber en 1 MB (nivel {e['nivel']})")
    comprueba(g['est']['err'] <= 0.5 + 1e-9 and g['est']['tri'] < g['triOrig'], 'el desvío total sigue dentro del límite pedido')
    m('quita', id=e['fuentes'][0]['id'])
    m('memoria', mb=0)

    # ---------- 4. archivado ----------
    print('4. Archivado y restauración')
    bib = os.path.join(T, 'biblioteca')
    m('archivoAnade', dir=bib, rutas=dxf1 + '|' + dxf2 + '|' + t)
    while m('archivoEstado')['trabajo']['activo']:
        time.sleep(0.2)
    e = m('archivoEstado')
    res = e['trabajo']['resultados']
    comprueba(len(res) == 3 and all(x['ok'] for x in res), f"3 ficheros archivados y verificados: {e['tamOrig']} → {e['tamBib']} bytes")
    comprueba(e['tamBib'] < e['tamOrig'] / 4, 'la biblioteca ocupa menos de la cuarta parte')
    man = [x['man'] for x in e['ficheros'] if x['nombre'] == 'LOM_MGD.dxf'][0]
    m('archivoRestaura', man=man, destino=os.path.join(T, 'rest'))
    while m('archivoEstado')['trabajo']['activo']:
        time.sleep(0.2)
    x = m('archivoEstado')['trabajo']['resultados'][0]
    comprueba(x['ok'] and open(x['ruta'], 'rb').read() == open(dxf1, 'rb').read(), 'el fichero restaurado es idéntico byte a byte al original')
    comprueba(os.path.exists(dxf1), 'el original sigue en su sitio')

    # ---------- 5. .duf: lectura, capas y copia reducida ----------
    print('5. .duf y copia reducida')
    import genera_duf, valida_duf, struct
    dufp = os.path.join(T, 'LOM_PRUEBA.duf')
    genera_duf.genera(dufp, n_gal=20, n_cam=8, n_otros=15)
    valida_duf.valida(dufp)
    m('anade', ruta=dufp)
    for _ in range(100):
        f = m('estado')['fuentes'][0]
        if f['estado'] == 'eligiendo capas': break
        time.sleep(0.1)
    capas = {c['nombre']: c for c in f['capas']}
    comprueba([c['nombre'] for c in f['capas'] if c['marcada']] == ['SCHEDULER\\TASK SOLIDS'], 'capas: marcada por defecto la de task solids')
    m('capas', id=f['id'], marcadas=capas['SCHEDULER\\TASK SOLIDS']['guid'] + ',' + capas['SCHEDULER\\TASK POLYGONS']['guid'])
    e = m.espera()
    f = e['fuentes'][0]
    g = [x for x in e['grupos'] if x['fuentes'] == ['LOM_PRUEBA.duf']][0]
    comprueba(f['estado'] == 'listo' and f['nPiezas'] == 28 and g['duf'], f"leídos {f['nPiezas']} sólidos; salida .duf disponible")
    comprueba(g['porActividad'] == 28 and g['est']['denso']['sol'] == 8, 'cámaras por el atributo Actividad: 8')
    r = m('exporta', clave=g['clave'], formatos='json,duf', dir=os.path.join(T, 'sal'))
    sd = [s for s in r['salidas'] if s['formato'] == 'duf'][0]
    comprueba(r['ok'] and not sd.get('error'), 'copia .duf escrita: ' + (sd.get('nota') or sd.get('error', '')))
    d0, r0 = valida_duf.valida(dufp)
    d1, r1 = valida_duf.valida(sd['ruta'])
    comprueba(True, 'la copia pasa la comprobación independiente (objetos seguidos, hashes xxHash64, cajas)')
    cls = lambda rs, c: [r for r in rs if r[1334] == c]
    comprueba(len(cls(r1, 206)) == 28 and len(cls(r1, 71)) == 8 and len(cls(r1, 767)) == 4 and len(cls(r1, 1500)) == 1, 'se quedan los 28 sólidos, las 8 polilíneas de la capa marcada, las 4 capas y los ajustes')
    t0 = sum(len(valida_duf.malla(d0, r)[0]) for r in cls(r0, 206)) // 5
    t1 = sum(len(valida_duf.malla(d1, r)[0]) for r in cls(r1, 206)) // 5
    comprueba(t1 < 0.8 * t0, f'sólidos reducidos: {t0} → {t1} triángulos')
    # recuento de entidades de la capa quitada y atributos intactos
    def cuenta(d, rs, nombre):
        r = [r for r in cls(rs, 767) if r[1428] == nombre][0]
        b = d[r[1429]:r[1430]]; k = b.index(b'X_ENTITIES_COUNT') + len('X_ENTITIES_COUNT')
        return struct.unpack_from('<i', b, k + 1)[0]
    comprueba(cuenta(d1, r1, 'DISEÑO\\RAMPAS') == 0 and cuenta(d1, r1, 'SCHEDULER\\TASK SOLIDS') == 28, 'X_ENTITIES_COUNT: 0 en la capa quitada y 28 en la de sólidos')
    at0 = {r[1333]: d0[r[1429]:r[1430]] for r in cls(r0, 206)}
    comprueba(all(at0[r[1333]] == d1[r[1429]:r[1430]] for r in cls(r1, 206)), 'atributos de los sólidos copiados byte a byte')
    J, S = lee_json([s for s in r['salidas'] if s['formato'] == 'json'][0]['ruta'])
    comprueba(len(S) == 28, 'JSON del .duf con sus 28 sólidos')
    # un .duf que no encaja (hash cambiado) no se copia
    malo = os.path.join(T, 'MALO.duf')
    d = bytearray(d0); r = r0[-1]
    k = d.index(r[(1331, 'raw')], valida_duf.struct.unpack_from('<q', d, len(d) - 92)[0]); d[k] ^= 0xff
    open(malo, 'wb').write(genera_duf.snappy_framed(bytes(d)))
    m('anade', ruta=malo)
    for _ in range(100):
        f2 = [x for x in m('estado')['fuentes'] if x['nombre'] == 'MALO.duf'][0]
        if f2['estado'] == 'eligiendo capas': break
        time.sleep(0.1)
    m('capas', id=f2['id'], marcadas=[c['guid'] for c in f2['capas'] if c['nombre'] == 'SCHEDULER\\TASK SOLIDS'][0])
    e = m.espera()
    gm = [x for x in e['grupos'] if 'MALO.duf' in x['fuentes']][0]
    r = m('exporta', clave=gm['clave'], formatos='duf', dir=os.path.join(T, 'sal'))
    errs = [s for s in r['salidas'] if s.get('error')]
    comprueba(errs and 'no encaja' in errs[0]['error'] and not os.path.exists(os.path.join(T, 'sal', 'MALO_reducido.duf')), 'un .duf que no encaja con el formato no se copia y se explica')
finally:
    proc.kill()

print('\nTODO CORRECTO' if not fallos else f'\n{len(fallos)} FALLOS: ' + '; '.join(fallos))
sys.exit(1 if fallos else 0)
