//! Lo que depende del sistema: memoria, diálogos de Windows, abrir la ventana (Edge en modo app),
//! el Explorador y el registro. En Linux (solo pruebas) hay versiones mínimas.

use std::path::PathBuf;

/// Carpeta de datos del programa (%LOCALAPPDATA%\Reductor_solidos).
pub fn carpeta_datos() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("Reductor_solidos");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Añade una línea al registro.
pub fn registro(msg: &str) {
    use std::io::Write;
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(carpeta_datos().join("registro.txt")) {
        let _ = writeln!(f, "{s} {msg}");
    }
}

#[derive(Default, Clone)]
pub struct Muestra {
    pub cpu: Option<f64>,
    pub cpu_proc: Option<f64>,
    pub mem_proc: Option<f64>,
    pub ram_libre: Option<f64>,
    pub gpu: Option<f64>,
    pub gpu_mem: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub nucleos: Vec<u32>,
    /// rendimiento del procesador respecto a su frecuencia nominal (%)
    pub frec: Option<f64>,
    /// lectura de disco (MB/s)
    pub disco: Option<f64>,
    /// temperatura de la zona térmica más caliente (°C)
    pub zona: Option<f64>,
    /// uso medio de los núcleos de rendimiento y de eficiencia (%)
    pub cpu_p: Option<f64>,
    pub cpu_e: Option<f64>,
}

#[cfg(windows)]
mod so {
    use super::Muestra;
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::{FILETIME, HWND};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::GENERIC_WRITE;
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::System::Console::{AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    use windows_sys::Win32::UI::Shell::{SHBrowseForFolderW, SHCreateItemFromParsingName, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

    fn w(s: &str) -> Vec<u16> { std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect() }
    fn de_w(b: &[u16]) -> String { std::ffi::OsString::from_wide(b).to_string_lossy().into_owned() }

    pub fn ram() -> (u64, u64) {
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 { return (8 << 30, 4 << 30); }
        (m.ullTotalPhys, m.ullAvailPhys)
    }

    fn duenio() -> HWND {
        let h = unsafe { GetForegroundWindow() };
        if !h.is_null() { unsafe { SetForegroundWindow(h) }; }
        h
    }

    /// Diálogo «Abrir» de Windows con selección múltiple.
    pub fn elegir_ficheros() -> Vec<String> {
        elegir_ficheros_de("Mallas (*.dxf; *.tridb; *.duf; *.dcf)\0*.dxf;*.tridb;*.duf;*.dcf\0Todos los ficheros\0*.*\0\0", "Elige los .dxf, .tridb, .duf o .dcf")
    }

    /// `filtro`: pares «texto\0patrones\0» terminados en otro \0.
    pub fn elegir_ficheros_de(filtro: &str, titulo: &str) -> Vec<String> {
        // los diálogos del Explorador necesitan COM en este hilo
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let mut buf = vec![0u16; 1 << 16];
        let filtro: Vec<u16> = filtro.encode_utf16().collect();
        let titulo = w(titulo);
        let mut o: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = duenio();
        o.lpstrFilter = filtro.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.lpstrTitle = titulo.as_ptr();
        o.Flags = OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if unsafe { GetOpenFileNameW(&mut o) } == 0 { return Vec::new(); }
        // una ruta, o carpeta\0nombre\0nombre\0\0
        let mut partes = Vec::new();
        let mut i = 0;
        while i < buf.len() && buf[i] != 0 {
            let j = buf[i..].iter().position(|&c| c == 0).map_or(buf.len(), |k| i + k);
            partes.push(de_w(&buf[i..j]));
            i = j + 1;
        }
        if partes.len() <= 1 { return partes; }
        let dir = std::path::PathBuf::from(&partes[0]);
        partes[1..].iter().map(|n| dir.join(n).to_string_lossy().into_owned()).collect()
    }

    /// método `i` de la tabla virtual de un objeto COM
    unsafe fn metodo<T: Copy>(o: *mut c_void, i: usize) -> T {
        let vt = *(o as *const *const *const c_void);
        std::mem::transmute_copy::<*const c_void, T>(&*vt.add(i))
    }
    type FLibera = unsafe extern "system" fn(*mut c_void) -> u32;

    /// Selector de carpetas moderno (IFileOpenDialog). Err si no se ha podido usar; Ok(None) si se cancela.
    fn carpeta_moderna(titulo: &str, inicial: &str) -> Result<Option<String>, ()> {
        type FMostrar = unsafe extern "system" fn(*mut c_void, HWND) -> i32;
        type FLeeOp = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
        type FPonOp = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        type FPonCarpeta = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
        type FPonTitulo = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
        type FResultado = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
        type FNombre = unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> i32;
        // IFileOpenDialog: IUnknown (0-2), Show 3, SetOptions 9, GetOptions 10, SetFolder 12, SetTitle 17, GetResult 20
        // IShellItem: GetDisplayName 5
        const CLSID_DIALOGO: GUID = GUID::from_u128(0xDC1C5A9C_E88A_4DDE_A5A1_60F82A20AEF7);
        const IID_DIALOGO: GUID = GUID::from_u128(0xD57C7288_D4AD_4768_BE02_9D969532D960);
        const IID_ELEMENTO: GUID = GUID::from_u128(0x43826D1E_E718_42EE_BC55_A1E261C37BFE);
        const FOS_PICKFOLDERS: u32 = 0x20;
        const FOS_FORCEFILESYSTEM: u32 = 0x40;
        const FOS_PATHMUSTEXIST: u32 = 0x800;
        const SIGDN_FILESYSPATH: i32 = 0x80058000u32 as i32;
        const CANCELADO: i32 = 0x800704C7u32 as i32;
        unsafe {
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let mut d: *mut c_void = std::ptr::null_mut();
            if CoCreateInstance(&CLSID_DIALOGO, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_DIALOGO, &mut d) < 0 || d.is_null() { return Err(()); }
            let libera: FLibera = metodo(d, 2);
            let mut op = 0u32;
            let _ = metodo::<FLeeOp>(d, 10)(d, &mut op);
            if metodo::<FPonOp>(d, 9)(d, op | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST) < 0 { libera(d); return Err(()); }
            let t = w(titulo);
            let _ = metodo::<FPonTitulo>(d, 17)(d, t.as_ptr());
            if !inicial.is_empty() && std::path::Path::new(inicial).is_dir() {
                let mut it: *mut c_void = std::ptr::null_mut();
                if SHCreateItemFromParsingName(w(inicial).as_ptr(), std::ptr::null_mut(), &IID_ELEMENTO, &mut it) >= 0 && !it.is_null() {
                    let _ = metodo::<FPonCarpeta>(d, 12)(d, it);
                    metodo::<FLibera>(it, 2)(it);
                }
            }
            let hr = metodo::<FMostrar>(d, 3)(d, duenio());
            if hr == CANCELADO { libera(d); return Ok(None); }
            if hr < 0 { libera(d); return Err(()); }
            let mut it: *mut c_void = std::ptr::null_mut();
            if metodo::<FResultado>(d, 20)(d, &mut it) < 0 || it.is_null() { libera(d); return Err(()); }
            let mut s: *mut u16 = std::ptr::null_mut();
            let hr = metodo::<FNombre>(it, 5)(it, SIGDN_FILESYSPATH, &mut s);
            metodo::<FLibera>(it, 2)(it);
            libera(d);
            if hr < 0 || s.is_null() { return Err(()); }
            let n = (0..).take_while(|&i| *s.add(i) != 0).count();
            let r = de_w(std::slice::from_raw_parts(s, n));
            CoTaskMemFree(s as *const c_void);
            Ok(Some(r))
        }
    }

    /// Selector de carpetas: el moderno y, si falla, el clásico en árbol.
    pub fn elegir_carpeta(titulo: &str, inicial: &str) -> Option<String> {
        match carpeta_moderna(titulo, inicial) {
            Ok(r) => return r,
            Err(()) => super::registro("el selector de carpetas moderno no está disponible: se usa el clásico"),
        }
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let t = w(titulo);
        let mut nombre = [0u16; 260];
        let mut b: BROWSEINFOW = unsafe { std::mem::zeroed() };
        b.hwndOwner = duenio();
        b.pszDisplayName = nombre.as_mut_ptr();
        b.lpszTitle = t.as_ptr();
        b.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let pidl = unsafe { SHBrowseForFolderW(&b) };
        if pidl.is_null() { return None; }
        let mut ruta = vec![0u16; 32768];
        let ok = unsafe { SHGetPathFromIDListW(pidl, ruta.as_mut_ptr()) };
        unsafe { CoTaskMemFree(pidl as *const c_void) };
        if ok == 0 { return None; }
        let n = ruta.iter().position(|&c| c == 0).unwrap_or(0);
        Some(de_w(&ruta[..n]))
    }

    /// Escribe en la consola desde la que se lanzó (el programa no tiene consola propia): para --servidor y --info.
    pub fn consola() {
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 { return; }
            let h = CreateFileW(w("CONOUT$").as_ptr(), GENERIC_WRITE, FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
            if !h.is_null() && h as isize != -1 { SetStdHandle(STD_OUTPUT_HANDLE, h); SetStdHandle(STD_ERROR_HANDLE, h); }
        }
    }

    /// Abre la página en Edge en modo app, con perfil propio. Si no hay Edge, en el navegador por defecto.
    pub fn abre_ventana(url: &str) {
        let perfil = super::carpeta_datos().join("edge");
        let cand: Vec<std::path::PathBuf> = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].iter().filter_map(|v| std::env::var_os(v)).map(|b| std::path::PathBuf::from(b).join("Microsoft").join("Edge").join("Application").join("msedge.exe")).collect();
        for e in cand {
            if !e.exists() { continue; }
            let r = std::process::Command::new(&e)
                .arg(format!("--app={url}")).arg(format!("--user-data-dir={}", perfil.display()))
                .args(["--no-first-run", "--no-default-browser-check", "--force_high_performance_gpu", "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows", "--window-size=1500,950"])
                .spawn();
            if r.is_ok() { return; }
        }
        let _ = std::process::Command::new("cmd").args(["/c", "start", "", url]).spawn();
    }

    /// Abre el Explorador con el fichero marcado.
    pub fn muestra(ruta: &str) {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{ruta}")).spawn();
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Nucleo { idle: i64, kernel: i64, user: i64, dpc: i64, intr: i64, n: u32, _r: u32 }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(clase: u32, buf: *mut c_void, largo: u32, devuelto: *mut u32) -> i32;
    }

    type Fn1 = unsafe extern "C" fn() -> i32;
    type FnH = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
    type FnU = unsafe extern "C" fn(*mut c_void, *mut [u32; 2]) -> i32;
    type FnM = unsafe extern "C" fn(*mut c_void, *mut [u64; 3]) -> i32;
    type FnT = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
    type FnN = unsafe extern "C" fn(*mut c_void, *mut u8, u32) -> i32;

    struct Nvml { h: *mut c_void, uso: FnU, mem: FnM, temp: FnT }

    pub struct Monitor { sis: (u64, u64, u64), proc_: u64, t: std::time::Instant, nuc: Vec<Nucleo>, nvml: Option<Nvml>, pub gpu: String, pub gpu_mem_total: u64, ncpu: usize, pdh: Option<Pdh>, pub p: Vec<bool>, pub hibrido: bool }

    /* --- contadores de rendimiento de Windows (PDH, con los nombres en inglés para que valgan en cualquier idioma) --- */
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ValorPdh { estado: u32, _r: u32, doble: f64 }
    #[repr(C)]
    struct ElementoPdh { _nombre: *const u16, valor: ValorPdh }
    #[link(name = "pdh")]
    extern "system" {
        fn PdhOpenQueryW(fuente: *const u16, dato: usize, q: *mut *mut c_void) -> u32;
        fn PdhAddEnglishCounterW(q: *mut c_void, ruta: *const u16, dato: usize, c: *mut *mut c_void) -> u32;
        fn PdhCollectQueryData(q: *mut c_void) -> u32;
        fn PdhGetFormattedCounterValue(c: *mut c_void, formato: u32, tipo: *mut u32, v: *mut ValorPdh) -> u32;
        fn PdhGetFormattedCounterArrayW(c: *mut c_void, formato: u32, tam: *mut u32, n: *mut u32, v: *mut ElementoPdh) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemCpuSetInformation(info: *mut u8, largo: u32, devuelto: *mut u32, proceso: *mut c_void, flags: u32) -> i32;
    }
    const PDH_DOBLE: u32 = 0x200;
    struct Pdh { q: *mut c_void, disco: *mut c_void, frec: *mut c_void, zona: *mut c_void }

    fn pdh() -> Option<Pdh> {
        unsafe {
            let mut q = std::ptr::null_mut();
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 { return None; }
            let anade = |ruta: &str| { let mut c = std::ptr::null_mut(); if PdhAddEnglishCounterW(q, w(ruta).as_ptr(), 0, &mut c) == 0 { c } else { std::ptr::null_mut() } };
            let p = Pdh { q, disco: anade("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"), frec: anade("\\Processor Information(_Total)\\% Processor Performance"), zona: anade("\\Thermal Zone Information(*)\\Temperature") };
            PdhCollectQueryData(q);
            Some(p)
        }
    }

    fn valor(c: *mut c_void) -> Option<f64> {
        if c.is_null() { return None; }
        let mut v = ValorPdh { estado: 1, _r: 0, doble: 0.0 };
        let r = unsafe { PdhGetFormattedCounterValue(c, PDH_DOBLE, std::ptr::null_mut(), &mut v) };
        if r == 0 && v.estado == 0 && v.doble.is_finite() { Some(v.doble) } else { None }
    }

    /// el mayor valor de un contador con varias instancias
    fn maximo(c: *mut c_void) -> Option<f64> {
        if c.is_null() { return None; }
        unsafe {
            let (mut tam, mut n) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(c, PDH_DOBLE, &mut tam, &mut n, std::ptr::null_mut());
            if tam == 0 { return None; }
            let mut buf = vec![0u64; (tam as usize + 7) / 8];
            if PdhGetFormattedCounterArrayW(c, PDH_DOBLE, &mut tam, &mut n, buf.as_mut_ptr() as *mut ElementoPdh) != 0 { return None; }
            let el = std::slice::from_raw_parts(buf.as_ptr() as *const ElementoPdh, n as usize);
            el.iter().filter(|e| e.valor.estado == 0 && e.valor.doble.is_finite()).map(|e| e.valor.doble).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))))
        }
    }

    /// núcleos de rendimiento (true) y de eficiencia (false), por procesador lógico
    fn clases(n: usize) -> Vec<bool> {
        unsafe {
            let mut largo = 0u32;
            GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut largo, std::ptr::null_mut(), 0);
            if largo == 0 { return vec![true; n]; }
            let mut b = vec![0u8; largo as usize];
            if GetSystemCpuSetInformation(b.as_mut_ptr(), largo, &mut largo, std::ptr::null_mut(), 0) == 0 { return vec![true; n]; }
            let mut cl = vec![None; n];
            let mut o = 0usize;
            while o + 19 <= largo as usize {
                let tam = u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
                let tipo = u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap());
                if tam == 0 { break; }
                let grupo = u16::from_le_bytes(b[o + 12..o + 14].try_into().unwrap());
                if tipo == 0 && grupo == 0 { let i = b[o + 14] as usize; if i < n { cl[i] = Some(b[o + 18]); } }
                o += tam;
            }
            let max = cl.iter().flatten().copied().max().unwrap_or(0);
            cl.iter().map(|c| c.map_or(true, |c| c == max)).collect()
        }
    }
    unsafe impl Send for Monitor {}

    fn ft(f: &FILETIME) -> u64 { ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64 }

    fn tiempos() -> ((u64, u64, u64), u64) {
        let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut i, mut k, mut u) = (z, z, z);
        unsafe { GetSystemTimes(&mut i, &mut k, &mut u) };
        let (mut c, mut e, mut pk, mut pu) = (z, z, z, z);
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut pk, &mut pu) };
        ((ft(&i), ft(&k), ft(&u)), ft(&pk) + ft(&pu))
    }

    fn nucleos(n: usize) -> Vec<Nucleo> {
        let mut v = vec![Nucleo::default(); n.max(1)];
        let mut dev = 0u32;
        let r = unsafe { NtQuerySystemInformation(8, v.as_mut_ptr() as *mut c_void, (v.len() * std::mem::size_of::<Nucleo>()) as u32, &mut dev) };
        if r < 0 { v.clear(); } else { v.truncate(dev as usize / std::mem::size_of::<Nucleo>()); }
        v
    }

    fn nvml() -> Option<(Nvml, String, u64)> {
        unsafe {
            let lib = LoadLibraryW(w("nvml.dll").as_ptr());
            if lib.is_null() { return None; }
            let f = |n: &[u8]| GetProcAddress(lib, n.as_ptr());
            let ini: Fn1 = std::mem::transmute(f(b"nvmlInit_v2\0")?);
            let por: FnH = std::mem::transmute(f(b"nvmlDeviceGetHandleByIndex_v2\0")?);
            let uso: FnU = std::mem::transmute(f(b"nvmlDeviceGetUtilizationRates\0")?);
            let mem: FnM = std::mem::transmute(f(b"nvmlDeviceGetMemoryInfo\0")?);
            let temp: FnT = std::mem::transmute(f(b"nvmlDeviceGetTemperature\0")?);
            let nom: FnN = std::mem::transmute(f(b"nvmlDeviceGetName\0")?);
            if ini() != 0 { return None; }
            let mut h: *mut c_void = std::ptr::null_mut();
            if por(0, &mut h) != 0 || h.is_null() { return None; }
            let mut b = [0u8; 96];
            let nombre = if nom(h, b.as_mut_ptr(), 96) == 0 { String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]).into_owned() } else { "NVIDIA".into() };
            let mut m = [0u64; 3];
            let total = if mem(h, &mut m) == 0 { m[0] } else { 0 };
            Some((Nvml { h, uso, mem, temp }, nombre, total))
        }
    }

    impl Monitor {
        pub fn nuevo() -> Monitor {
            let ncpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
            let (sis, proc_) = tiempos();
            let (nv, gpu, total) = match nvml() { Some((a, b, c)) => (Some(a), b, c), None => (None, String::new(), 0) };
            let p = clases(ncpu);
            let hibrido = p.iter().any(|&x| x) && p.iter().any(|&x| !x);
            Monitor { sis, proc_, t: std::time::Instant::now(), nuc: nucleos(ncpu), nvml: nv, gpu, gpu_mem_total: total, ncpu, pdh: pdh(), p, hibrido }
        }
        pub fn hay_nvml(&self) -> bool { self.nvml.is_some() }
        pub fn muestra(&mut self) -> Muestra {
            let mut m = Muestra::default();
            let (sis, proc_) = tiempos();
            let seg = self.t.elapsed().as_secs_f64().max(0.001);
            self.t = std::time::Instant::now();
            let (di, dk, du) = (sis.0.saturating_sub(self.sis.0), sis.1.saturating_sub(self.sis.1), sis.2.saturating_sub(self.sis.2));
            if dk + du > 0 { m.cpu = Some(100.0 * (1.0 - di as f64 / (dk + du) as f64).clamp(0.0, 1.0)); }
            m.cpu_proc = Some((100.0 * proc_.saturating_sub(self.proc_) as f64 / 1e7 / seg / self.ncpu as f64).clamp(0.0, 100.0));
            self.sis = sis;
            self.proc_ = proc_;
            let nuc = nucleos(self.ncpu);
            if nuc.len() == self.nuc.len() {
                for (a, b) in self.nuc.iter().zip(nuc.iter()) {
                    let (tot, idle) = ((b.kernel - a.kernel + b.user - a.user) as f64, (b.idle - a.idle) as f64);
                    m.nucleos.push(if tot > 0.0 { (100.0 * (1.0 - idle / tot)).clamp(0.0, 100.0).round() as u32 } else { 0 });
                }
            }
            self.nuc = nuc;
            let mut pm: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
            pm.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pm, pm.cb) } != 0 { m.mem_proc = Some(pm.WorkingSetSize as f64); }
            if self.hibrido && m.nucleos.len() == self.p.len() {
                let media = |p: bool| { let v: Vec<f64> = m.nucleos.iter().zip(&self.p).filter(|x| *x.1 == p).map(|x| *x.0 as f64).collect(); if v.is_empty() { None } else { Some(v.iter().sum::<f64>() / v.len() as f64) } };
                m.cpu_p = media(true);
                m.cpu_e = media(false);
            }
            if let Some(p) = &self.pdh {
                unsafe { PdhCollectQueryData(p.q) };
                m.disco = valor(p.disco).map(|x| x / 1e6);
                m.frec = valor(p.frec);
                // la zona térmica viene en kelvin
                m.zona = maximo(p.zona).map(|k| k - 273.15).filter(|&c| c > 0.0 && c < 150.0);
            }
            m.ram_libre = Some(ram().1 as f64);
            if let Some(n) = &self.nvml {
                unsafe {
                    let mut u = [0u32; 2];
                    if (n.uso)(n.h, &mut u) == 0 { m.gpu = Some(u[0] as f64); }
                    let mut g = [0u64; 3];
                    if (n.mem)(n.h, &mut g) == 0 { m.gpu_mem = Some(g[2] as f64); }
                    let mut t = 0u32;
                    if (n.temp)(n.h, 0, &mut t) == 0 { m.gpu_temp = Some(t as f64); }
                }
            }
            m
        }
    }
}

#[cfg(not(windows))]
mod so {
    use super::Muestra;

    fn meminfo(k: &str) -> u64 {
        std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| t.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1).and_then(|x| x.parse::<u64>().ok()))).unwrap_or(4 << 20) * 1024
    }
    pub fn ram() -> (u64, u64) { (meminfo("MemTotal:"), meminfo("MemAvailable:")) }
    pub fn elegir_ficheros() -> Vec<String> { Vec::new() }
    pub fn elegir_ficheros_de(_filtro: &str, _titulo: &str) -> Vec<String> { Vec::new() }
    pub fn elegir_carpeta(_titulo: &str, _inicial: &str) -> Option<String> { None }
    pub fn consola() {}
    pub fn abre_ventana(_url: &str) {}
    pub fn muestra(_ruta: &str) {}

    pub struct Monitor { pub gpu: String, pub gpu_mem_total: u64, pub p: Vec<bool>, pub hibrido: bool }
    impl Monitor {
        pub fn nuevo() -> Monitor { Monitor { gpu: String::new(), gpu_mem_total: 0, p: vec![true; std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)], hibrido: false } }
        pub fn hay_nvml(&self) -> bool { false }
        pub fn muestra(&mut self) -> Muestra { Muestra { ram_libre: Some(ram().1 as f64), ..Default::default() } }
    }
}

pub use so::*;
