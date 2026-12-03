//! Saber que programa tiene abierto un archivo y poder cerrarlo.
//!
//! Cuando Windows no deja mover un archivo porque otro programa lo tiene abierto,
//! la aplicacion puede averiguar CUAL es usando la API **Restart Manager** (la misma
//! que usa Windows para sus mensajes de "archivo en uso") y ofrecer cerrarlo para
//! poder continuar.

use std::path::Path;

/// Un programa que tiene abierto el archivo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proceso {
    pub pid: u32,
    pub nombre: String,
}

impl Proceso {
    /// Texto para el usuario: "Velocity Browser (proceso 1234)".
    pub fn descripcion(&self) -> String {
        format!("{} (proceso {})", self.nombre, self.pid)
    }
}


// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod api {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;

    #[link(name = "RstrtMgr")]
    extern "system" {
        pub fn RmStartSession(psessionhandle: *mut u32, dwsessionflags: u32, strsessionkey: *mut u16) -> u32;
        pub fn RmRegisterResources(
            dwsessionhandle: u32,
            nfiles: u32,
            rgsfilenames: *const *const u16,
            napplications: u32,
            rgapplications: *const *const u16,
            nservices: u32,
            rgsservicenames: *const *const u16,
        ) -> u32;
        pub fn RmGetList(
            dwsessionhandle: u32,
            pnprocinfoneeded: *mut u32,
            pnprocinfo: *mut u32,
            rgaffectedapps: *mut RmProcessInfo,
            lpdwrebootreasons: *mut u32,
        ) -> u32;
        pub fn RmEndSession(dwsessionhandle: u32) -> u32;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct FileTime {
        pub low: u32,
        pub high: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct RmUniqueProcess {
        pub pid: u32,
        pub start: FileTime,
    }

    pub const CCH_RM_MAX_APP_NAME: usize = 255;
    pub const CCH_RM_MAX_SVC_NAME: usize = 63;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct RmProcessInfo {
        pub process: RmUniqueProcess,
        pub app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
        pub service_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
        pub application_type: u32,
        pub app_status: u32,
        pub ts_session_id: u32,
        pub restartable: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn EnumWindows(
            lpenumfunc: Option<unsafe extern "system" fn(Handle, isize) -> i32>,
            lparam: isize,
        ) -> i32;
        pub fn GetWindowThreadProcessId(hwnd: Handle, lpdwprocessid: *mut u32) -> u32;
        pub fn IsWindowVisible(hwnd: Handle) -> i32;
        pub fn PostMessageW(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn OpenProcess(dwdesiredaccess: u32, binherithandle: i32, dwprocessid: u32) -> Handle;
        pub fn WaitForSingleObject(hhandle: Handle, dwmilliseconds: u32) -> u32;
        pub fn TerminateProcess(hprocess: Handle, uexitcode: u32) -> i32;
        pub fn CloseHandle(hobject: Handle) -> i32;
    }

    pub const SYNCHRONIZE: u32 = 0x0010_0000;
    pub const PROCESS_TERMINATE: u32 = 0x0000_0001;
    pub const WAIT_OBJECT_0: u32 = 0;

    pub const WM_CLOSE: u32 = 0x0010;
    pub const ERROR_MORE_DATA: u32 = 234;
}

/// Programas que tienen abierto ese archivo (sin contarnos a nosotros mismos).
#[cfg(windows)]
pub fn quien_lo_tiene_abierto(path: &Path) -> Vec<Proceso> {
    use api::*;
    use std::os::windows::ffi::OsStrExt;

    let mut salida = Vec::new();
    let mut sesion: u32 = 0;
    let mut clave = [0u16; 33]; // CCH_RM_SESSION_KEY + 1
    unsafe {
        if RmStartSession(&mut sesion, 0, clave.as_mut_ptr()) != 0 {
            return salida;
        }
    }

    let ruta: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let ficheros: [*const u16; 1] = [ruta.as_ptr()];
    let registro = unsafe {
        RmRegisterResources(
            sesion,
            1,
            ficheros.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        )
    };
    if registro != 0 {
        unsafe { RmEndSession(sesion) };
        return salida;
    }

    let mut necesarios: u32 = 0;
    let mut cuantos: u32 = 0;
    let mut motivos: u32 = 0;
    let mut resultado =
        unsafe { RmGetList(sesion, &mut necesarios, &mut cuantos, std::ptr::null_mut(), &mut motivos) };

    if resultado == ERROR_MORE_DATA && necesarios > 0 {
        let mut lista: Vec<RmProcessInfo> = Vec::with_capacity(necesarios as usize);
        cuantos = necesarios;
        resultado = unsafe {
            RmGetList(
                sesion,
                &mut necesarios,
                &mut cuantos,
                lista.as_mut_ptr(),
                &mut motivos,
            )
        };
        if resultado == 0 {
            unsafe { lista.set_len(cuantos as usize) };
            let yo = std::process::id();
            for info in &lista {
                let pid = info.process.pid;
                if pid == 0 || pid == yo {
                    continue;
                }
                let nombre: String = info
                    .app_name
                    .iter()
                    .take_while(|c| **c != 0)
                    .map(|c| char::from_u32(*c as u32).unwrap_or('?'))
                    .collect();
                let nombre = if nombre.trim().is_empty() {
                    format!("programa {}", pid)
                } else {
                    nombre.trim().to_string()
                };
                if !salida.iter().any(|p: &Proceso| p.pid == pid) {
                    salida.push(Proceso { pid, nombre });
                }
            }
        }
    }

    unsafe { RmEndSession(sesion) };
    salida
}

#[cfg(not(windows))]
pub fn quien_lo_tiene_abierto(_path: &Path) -> Vec<Proceso> {
    Vec::new()
}

/// Pide al programa que se cierre y, si no responde a tiempo, lo fuerza.
pub fn cerrar_proceso(pid: u32) -> Result<(), String> {
    cerrar_proceso_esperando(pid, 6000)
}

/// Igual que [`cerrar_proceso`] pero eligiendo cuanto esperar a que se cierre solo.
pub fn cerrar_proceso_esperando(pid: u32, espera_ms: u32) -> Result<(), String> {
    if pid == 0 {
        return Err("proceso no valido".to_string());
    }
    if pid == std::process::id() {
        return Err("la aplicacion no se cierra a si misma".to_string());
    }
    pedir_que_se_cierre(pid);
    if esperar_a_que_termine(pid, espera_ms) {
        return Ok(());
    }
    forzar_cierre(pid)?;
    if esperar_a_que_termine(pid, 3000) {
        Ok(())
    } else {
        Err("el programa no se cerro".to_string())
    }
}

/// true si el proceso ya no esta en marcha (o no se puede abrir).
#[cfg(windows)]
pub fn ya_no_existe(pid: u32) -> bool {
    use api::*;
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true;
        }
        let r = WaitForSingleObject(h, 0);
        CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

#[cfg(not(windows))]
pub fn ya_no_existe(_pid: u32) -> bool {
    true
}

/// Manda cerrar las ventanas visibles del programa (cierre normal, como pulsar la X).
#[cfg(windows)]
fn pedir_que_se_cierre(pid: u32) {
    use api::*;

    static OBJETIVO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    OBJETIVO.store(pid, std::sync::atomic::Ordering::SeqCst);

    unsafe extern "system" fn visitar(ventana: Handle, _dato: isize) -> i32 {
        let objetivo = OBJETIVO.load(std::sync::atomic::Ordering::SeqCst);
        let mut dueno: u32 = 0;
        unsafe { GetWindowThreadProcessId(ventana, &mut dueno) };
        if dueno == objetivo && unsafe { IsWindowVisible(ventana) } != 0 {
            unsafe { PostMessageW(ventana, WM_CLOSE, 0, 0) };
        }
        1 // seguir con la siguiente ventana
    }

    unsafe { EnumWindows(Some(visitar), 0) };
}

#[cfg(not(windows))]
fn pedir_que_se_cierre(_pid: u32) {}

/// Espera a que el proceso termine; true si ya no esta.
#[cfg(windows)]
fn esperar_a_que_termine(pid: u32, ms: u32) -> bool {
    use api::*;
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true;
        }
        let r = WaitForSingleObject(h, ms);
        CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

#[cfg(not(windows))]
fn esperar_a_que_termine(_pid: u32, _ms: u32) -> bool {
    true
}

/// Cierre forzado (ultimo recurso, cuando el programa no responde).
#[cfg(windows)]
fn forzar_cierre(pid: u32) -> Result<(), String> {
    use api::*;
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return Err("Windows no dejo cerrar ese programa (puede que necesite permisos de administrador)".to_string());
        }
        let ok = TerminateProcess(h, 1);
        CloseHandle(h);
        if ok == 0 {
            Err("Windows no dejo cerrar ese programa".to_string())
        } else {
            Ok(())
        }
    }
}

#[cfg(not(windows))]
fn forzar_cierre(_pid: u32) -> Result<(), String> {
    Err("cerrar programas solo esta disponible en Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_archivo_que_nadie_usa_no_tiene_duenos() {
        let p = std::env::temp_dir().join("rust-movee-sin-duenos.txt");
        std::fs::write(&p, b"nada").unwrap();
        let quienes = quien_lo_tiene_abierto(&p);
        assert!(
            quienes.iter().all(|x| x.pid != std::process::id()),
            "no deberia aparecer la propia aplicacion"
        );
        let _ = std::fs::remove_file(&p);
    }


}
