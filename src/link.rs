//! Enlaces de directorio de Windows ("junctions").
//!
//! Despues de mover una carpeta a otro disco podemos dejar, en la ruta original,
//! un enlace que apunta a la carpeta nueva. Windows resuelve el enlace de forma
//! transparente: cualquier programa que abra `C:\Juegos\MiJuego` acaba leyendo
//! `D:\Juegos\MiJuego`, sin saberlo.
//!
//! Se usa un *junction* y no un enlace simbolico porque:
//!   * los junctions NO necesitan permisos de administrador,
//!   * funcionan en cualquier Windows desde Vista,
//!   * y son exactamente lo que hace `mklink /J`.
//!
//! Limitaciones reales (se comprueban y se explican al usuario):
//!   * el volumen donde se crea el enlace debe ser NTFS,
//!   * el destino debe ser una ruta local (no una carpeta de red).
//!
//! El bloque `REPARSE_DATA_BUFFER` que espera Windows se midio leyendo un enlace
//! creado por el propio Windows (`mklink /J`), y NO es exactamente el que aparece
//! en la documentacion: el nombre empieza en el desplazamiento 16 (no hay campo
//! `Flags`) y `ReparseDataLength` incluye los dos ceros finales. La prueba
//! `nuestro_bloque_es_igual_al_de_windows` compara ambas cosas byte a byte.

use std::path::Path;

/// true si la ruta es un enlace de directorio (junction) o un enlace simbolico.
pub fn es_enlace(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Llamadas a Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod api {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    pub type Handle = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateFileW(
            lpfilename: *const u16,
            dwdesiredaccess: u32,
            dwsharemode: u32,
            lpsecurityattributes: *mut c_void,
            dwcreationdisposition: u32,
            dwflagsandattributes: u32,
            htemplatefile: Handle,
        ) -> Handle;
        pub fn DeviceIoControl(
            hdevice: Handle,
            dwiocontrolcode: u32,
            lpinbuffer: *mut c_void,
            ninbuffersize: u32,
            lpoutbuffer: *mut c_void,
            noutbuffersize: u32,
            lpbytesreturned: *mut u32,
            lpoverlapped: *mut c_void,
        ) -> i32;
        pub fn CloseHandle(hobject: Handle) -> i32;
    }

    pub const GENERIC_READ: u32 = 0x8000_0000;
    pub const GENERIC_WRITE: u32 = 0x4000_0000;
    pub const FILE_SHARE_READ: u32 = 0x0000_0001;
    pub const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    pub const FILE_SHARE_DELETE: u32 = 0x0000_0004;
    pub const OPEN_EXISTING: u32 = 3;
    pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    pub const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    pub const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    pub const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00A8;
    pub const INVALID_HANDLE: Handle = -1isize as Handle;

    pub fn abrir_con_reparse(p: &Path, acceso: u32) -> Result<Handle, String> {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                acceso,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE {
            return Err(format!(
                "no se pudo abrir la carpeta ({})",
                std::io::Error::last_os_error()
            ));
        }
        Ok(h)
    }

    /// Ruta absoluta, sin el prefijo `\\?\` que anade `canonicalize`.
    pub fn destino_absoluto(destino: &Path) -> PathBuf {
        match std::fs::canonicalize(destino) {
            Ok(p) => {
                let s = p.to_string_lossy().to_string();
                PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s).to_string())
            }
            Err(_) => destino.to_path_buf(),
        }
    }

    /// Lee el bloque de punto de repeticion (reparse point) de una ruta.
    pub fn leer_reparse(p: &Path) -> Result<Vec<u8>, String> {
        let h = abrir_con_reparse(p, GENERIC_READ)?;
        let mut buf = vec![0u8; 16384];
        let mut devuelto: u32 = 0;
        let ok = unsafe {
            DeviceIoControl(
                h,
                FSCTL_GET_REPARSE_POINT,
                std::ptr::null_mut(),
                0,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut devuelto,
                std::ptr::null_mut(),
            )
        };
        let err = std::io::Error::last_os_error();
        unsafe { CloseHandle(h) };
        if ok == 0 {
            return Err(format!("no se pudo leer el punto de repeticion: {}", err));
        }
        buf.truncate(devuelto as usize);
        Ok(buf)
    }

    /// Monta el bloque de datos tal y como lo escribe Windows (formato medido).
    pub fn bloque_mount_point(destino_txt: &str) -> Vec<u8> {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        let sustituto = format!(r"\??\{}", destino_txt);
        let sub_w: Vec<u16> = OsStr::new(&sustituto).encode_wide().chain(Some(0)).collect();
        let vis_w: Vec<u16> = OsStr::new(destino_txt).encode_wide().chain(Some(0)).collect();
        let sub_len = (sub_w.len() - 1) * 2; // sin el cero final
        let vis_len = (vis_w.len() - 1) * 2;

        // 8 bytes de cabecera + 8 de desplazamientos/longitudes + los dos nombres
        // (cada uno con su cero final).
        let datos = 8 + (sub_len + 2) + (vis_len + 2);
        let total = 8 + datos;
        let mut buf = vec![0u8; total];

        buf[0..4].copy_from_slice(&0xA000_0003u32.to_le_bytes()); // tag de punto de montaje
        buf[4..6].copy_from_slice(&(datos as u16).to_le_bytes());
        buf[6..8].copy_from_slice(&0u16.to_le_bytes()); // reservado
        buf[8..10].copy_from_slice(&0u16.to_le_bytes()); // SubstituteNameOffset
        buf[10..12].copy_from_slice(&(sub_len as u16).to_le_bytes());
        buf[12..14].copy_from_slice(&((sub_len + 2) as u16).to_le_bytes()); // PrintNameOffset
        buf[14..16].copy_from_slice(&(vis_len as u16).to_le_bytes());

        let mut pos = 16;
        for w in sub_w.iter().chain(vis_w.iter()) {
            buf[pos..pos + 2].copy_from_slice(&w.to_le_bytes());
            pos += 2;
        }
        buf
    }
}

// ---------------------------------------------------------------------------
// Crear el enlace
// ---------------------------------------------------------------------------

/// Crea un enlace en `enlace` que apunta a la carpeta real `destino`.
///
/// `enlace` debe ser una carpeta vacia que ya exista (si no existe, se crea).
#[cfg(windows)]
pub fn crear_junction(enlace: &Path, destino: &Path) -> Result<(), String> {
    use api::*;
    use std::ffi::c_void;

    if !destino.is_dir() {
        return Err(format!(
            "la carpeta de destino del enlace no existe: {}",
            destino.display()
        ));
    }
    let destino_abs = destino_absoluto(destino);
    if !destino_abs.is_absolute() {
        return Err("la carpeta de destino del enlace debe ser una ruta absoluta".to_string());
    }
    let destino_txt = destino_abs.to_string_lossy().to_string();
    if destino_txt.starts_with(r"\\") {
        return Err("un enlace de tipo junction no puede apuntar a una carpeta de red".to_string());
    }

    // El enlace tiene que ser una carpeta que ya exista.
    if std::fs::symlink_metadata(enlace).is_err() {
        std::fs::create_dir_all(enlace)
            .map_err(|e| format!("no se pudo crear {}: {}", enlace.display(), e))?;
    }

    let mut buf = bloque_mount_point(&destino_txt);
    let total = buf.len() as u32;

    let h = abrir_con_reparse(enlace, GENERIC_WRITE)?;
    let mut devuelto: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            h,
            FSCTL_SET_REPARSE_POINT,
            buf.as_mut_ptr() as *mut c_void,
            total,
            std::ptr::null_mut(),
            0,
            &mut devuelto,
            std::ptr::null_mut(),
        )
    };
    let err = std::io::Error::last_os_error();
    unsafe { CloseHandle(h) };
    if ok == 0 {
        return Err(format!(
            "Windows no acepto el enlace ({}). El disco de la ruta original debe ser NTFS \
             (no exFAT, ni FAT32, ni una unidad de red).",
            err
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn crear_junction(_enlace: &Path, _destino: &Path) -> Result<(), String> {
    Err("los enlaces de directorio solo existen en Windows".to_string())
}

/// Lee el destino al que apunta un enlace ya creado.
///
/// Se usa para verificar que el enlace quedo bien y para poder decirlo con datos
/// (no basta con "parece que se creo": se lee del propio enlace).
#[cfg(windows)]
pub fn destino_del_enlace(p: &Path) -> Option<String> {
    let buf = api::leer_reparse(p).ok()?;
    if buf.len() < 16 {
        return None;
    }
    let visible_off = u16::from_le_bytes([buf[12], buf[13]]) as usize;
    let visible_len = u16::from_le_bytes([buf[14], buf[15]]) as usize;
    let inicio = 16 + visible_off;
    let fin = (inicio + visible_len).min(buf.len());
    if inicio >= fin {
        return None;
    }
    let texto: Vec<u16> = buf[inicio..fin]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(String::from_utf16_lossy(&texto))
}

#[cfg(not(windows))]
pub fn destino_del_enlace(_p: &Path) -> Option<String> {
    None
}

/// true si la ruta es un junction de directorio (frente a un enlace simbolico).
#[cfg(windows)]
pub fn es_junction(p: &Path) -> bool {
    match api::leer_reparse(p) {
        Ok(b) if b.len() >= 4 => {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 0xA000_0003
        }
        _ => false,
    }
}

#[cfg(not(windows))]
pub fn es_junction(_p: &Path) -> bool {
    false
}

/// Crea un enlace simbolico. Necesita permisos de administrador o el Modo para
/// desarrolladores de Windows (los junctions de carpeta no los necesitan).
#[cfg(windows)]
pub fn crear_symlink(enlace: &Path, destino: &Path, es_dir: bool) -> Result<(), String> {
    let r = if es_dir {
        std::os::windows::fs::symlink_dir(destino, enlace)
    } else {
        std::os::windows::fs::symlink_file(destino, enlace)
    };
    r.map_err(|e| {
        format!(
            "{} (los enlaces simbolicos necesitan permisos de administrador o el Modo \
             para desarrolladores; los junctions de carpeta no)",
            e
        )
    })
}

#[cfg(not(windows))]
pub fn crear_symlink(_enlace: &Path, _destino: &Path, _es_dir: bool) -> Result<(), String> {
    Err("los enlaces solo existen en Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detecta_enlaces() {
        let falso = std::env::temp_dir().join("rust-movee-link-test-inexistente");
        assert!(!es_enlace(&falso));
    }

    /// Prueba real de extremo a extremo: crear el enlace, leer por el y escribir por el.
    #[cfg(windows)]
    #[test]
    fn crea_y_usa_el_enlace() {
        let base = std::env::temp_dir().join(format!("rust-movee-link-{}", std::process::id()));
        let real = base.join("disco_nuevo").join("micarpeta");
        let enlace = base.join("ruta_original").join("micarpeta");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("dato.txt"), b"contenido real").unwrap();
        std::fs::create_dir_all(enlace.parent().unwrap()).unwrap();

        crear_junction(&enlace, &real).expect("el enlace deberia crearse");
        assert!(es_enlace(&enlace), "deberia ser un enlace");
        assert_eq!(
            std::fs::read(enlace.join("dato.txt")).unwrap(),
            b"contenido real"
        );
        std::fs::write(enlace.join("nuevo.txt"), b"escrito por el enlace").unwrap();
        assert_eq!(
            std::fs::read(real.join("nuevo.txt")).unwrap(),
            b"escrito por el enlace"
        );

        let _ = std::fs::remove_dir(&enlace);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Compara nuestro bloque con el que escribe el propio Windows.
    #[cfg(windows)]
    #[test]
    fn nuestro_bloque_es_igual_al_de_windows() {
        use api::*;
        let base = std::env::temp_dir().join(format!("rust-movee-fmt-{}", std::process::id()));
        let real = base.join("real");
        let de_windows = base.join("de_windows");
        let nuestro = base.join("nuestro");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&real).unwrap();

        let salida = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                &de_windows.to_string_lossy(),
                &real.to_string_lossy(),
            ])
            .output()
            .expect("no se pudo ejecutar mklink");
        assert!(
            de_windows.exists(),
            "mklink no creo el enlace: {} {}",
            String::from_utf8_lossy(&salida.stdout),
            String::from_utf8_lossy(&salida.stderr)
        );

        std::fs::create_dir_all(&nuestro).unwrap();
        crear_junction(&nuestro, &real).expect("nuestro enlace deberia crearse");

        let a = leer_reparse(&de_windows).expect("leer el de Windows");
        let b = leer_reparse(&nuestro).expect("leer el nuestro");
        assert_eq!(
            a, b,
            "el bloque de datos no coincide con el de Windows ({} contra {} bytes)",
            a.len(),
            b.len()
        );

        let _ = std::fs::remove_dir(&de_windows);
        let _ = std::fs::remove_dir(&nuestro);
        let _ = std::fs::remove_dir_all(&base);
    }
}
