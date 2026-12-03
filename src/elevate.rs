//! Permisos de administrador: saber si los tenemos y pedirlos de la forma mas facil.
//!
//! Mover archivos casi nunca necesita permisos especiales, pero si el origen o el
//! destino estan en carpetas protegidas por Windows (Program Files, la carpeta de
//! Windows, `htdocs` de XAMPP, carpetas de otro usuario...), Windows responde
//! "Acceso denegado" al borrar el original. Con un clic la aplicacion se reinicia
//! pidiendo esos permisos.

#[cfg(windows)]
pub fn es_administrador() -> bool {
    use std::ffi::c_void;
    type Handle = *mut c_void;

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(
            processhandle: Handle,
            desiredaccess: u32,
            tokenhandle: *mut Handle,
        ) -> i32;
        fn GetTokenInformation(
            tokenhandle: Handle,
            tokeninformationclass: u32,
            tokeninformation: *mut c_void,
            tokeninformationlength: u32,
            returnlength: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(hobject: Handle) -> i32;
    }

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION: u32 = 20;

    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }

    unsafe {
        let mut token: Handle = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevacion = TokenElevation {
            token_is_elevated: 0,
        };
        let mut devuelto: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION,
            &mut elevacion as *mut _ as *mut c_void,
            std::mem::size_of::<TokenElevation>() as u32,
            &mut devuelto,
        );
        CloseHandle(token);
        ok != 0 && elevacion.token_is_elevated != 0
    }
}

#[cfg(not(windows))]
pub fn es_administrador() -> bool {
    false
}

/// Vuelve a abrir la aplicacion pidiendo permisos de administrador (aviso de Windows).
///
/// Si el usuario acepta, esta instancia debe cerrarse: la nueva ya trae los permisos.
#[cfg(windows)]
pub fn reiniciar_como_administrador() -> Result<(), String> {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lpoperation: *const u16,
            lpfile: *const u16,
            lpparameters: *const u16,
            lpdirectory: *const u16,
            nshowcmd: i32,
        ) -> *mut c_void;
    }

    let exe = std::env::current_exe().map_err(|e| format!("no se encuentra el programa: {}", e))?;
    let carpeta = exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    // Se le pasan los mismos argumentos con los que se abrio esta instancia.
    let parametros: Vec<String> = std::env::args().skip(1).collect();
    let parametros = parametros.join(" ");

    let op: Vec<u16> = OsStr::new("runas").encode_wide().chain(Some(0)).collect();
    let archivo: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let args: Vec<u16> = OsStr::new(&parametros).encode_wide().chain(Some(0)).collect();
    let dir: Vec<u16> = carpeta.as_os_str().encode_wide().chain(Some(0)).collect();

    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            archivo.as_ptr(),
            args.as_ptr(),
            dir.as_ptr(),
            1, // SW_SHOWNORMAL
        )
    };
    let codigo = r as isize;
    if codigo <= 32 {
        return Err(explica_codigo(codigo).to_string());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn reiniciar_como_administrador() -> Result<(), String> {
    Err("los permisos de administrador solo aplican en Windows".to_string())
}

/// Traduce el codigo de error que devuelve ShellExecuteW.
#[cfg(windows)]
fn explica_codigo(c: isize) -> &'static str {
    match c {
        0 => "no hay memoria suficiente",
        2 => "no se encontro el programa",
        3 => "no se encontro la carpeta",
        5 => "Windows denego el acceso (puede que hayas cancelado el aviso de permisos)",
        8 => "no hay memoria suficiente",
        26 => "no se pudo compartir el programa",
        27 => "la asociacion de archivos esta incompleta",
        28 => "no se pudo completar la operacion (DDE agoto el tiempo)",
        29 => "no se pudo completar la operacion (fallo DDE)",
        30 => "la operacion DDE esta en curso",
        31 => "no hay ninguna aplicacion asociada a este archivo",
        32 => "no se encontro la biblioteca necesaria",
        _ => "Windows no pudo abrir el programa con permisos de administrador",
    }
}
