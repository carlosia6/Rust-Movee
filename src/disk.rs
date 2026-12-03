//! Informacion de discos y volumenes (Windows): letras, etiquetas, tipo y espacio libre.
//!
//! Se usa `sysinfo` (Rust puro, sin FFI a mano) y se completa con utilidades de rutas
//! para saber si dos rutas estan en el mismo disco.

use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Drive {
    /// Punto de montaje, normalmente "C:\".
    pub mount: PathBuf,
    /// Etiqueta del volumen ("Datos", "Windows"...). Puede venir vacia.
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub kind: String,
    /// Sistema de archivos (NTFS, exFAT, FAT32...).
    pub fs: String,
    pub removable: bool,
}

impl Drive {
    pub fn letter(&self) -> String {
        self.mount.to_string_lossy().trim_end_matches('\\').to_string()
    }

}

fn kind_str(k: sysinfo::DiskKind) -> String {
    match k {
        sysinfo::DiskKind::HDD => "Disco duro".to_string(),
        sysinfo::DiskKind::SSD => "SSD".to_string(),
        _ => "Disco".to_string(),
    }
}

/// Todos los volumenes montados, ordenados por letra.
pub fn list_drives() -> Vec<Drive> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut v: Vec<Drive> = disks
        .iter()
        .map(|d| Drive {
            mount: d.mount_point().to_path_buf(),
            label: d.name().to_string_lossy().trim().to_string(),
            total: d.total_space(),
            free: d.available_space(),
            kind: kind_str(d.kind()),
            fs: d.file_system().to_string_lossy().trim().to_string(),
            removable: d.is_removable(),
        })
        .collect();
    v.retain(|d| d.total > 0);
    v.sort_by(|a, b| a.mount.cmp(&b.mount));
    v
}

/// Raiz del volumen de una ruta: "D:\fotos\a.jpg" -> "D:\"; UNC -> "\\servidor\recurso\".
pub fn volume_root(path: &Path) -> Option<PathBuf> {
    match path.components().next() {
        Some(Component::Prefix(p)) => {
            let s = p.as_os_str().to_string_lossy().to_string();
            if s.starts_with("\\\\") {
                // UNC: \\servidor\recurso -> nos quedamos con el prefijo tal cual.
                Some(PathBuf::from(s))
            } else {
                Some(PathBuf::from(format!("{}\\", s.trim_end_matches('\\'))))
            }
        }
        Some(Component::RootDir) => Some(PathBuf::from("\\")),
        _ => None,
    }
}

/// true si las dos rutas estan en el mismo volumen (mismo disco).
pub fn same_volume(a: &Path, b: &Path) -> bool {
    match (volume_root(a), volume_root(b)) {
        (Some(x), Some(y)) => x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase(),
        _ => false,
    }
}

/// Espacio libre del volumen que contiene `path`, buscando en la lista de discos.
pub fn free_space(path: &Path) -> Option<u64> {
    let drives = list_drives();
    pick_drive(&drives, path).map(|d| d.free)
}


/// Sistema de archivos del volumen que contiene la ruta (NTFS, exFAT...).
pub fn file_system_of(path: &Path) -> Option<String> {
    let drives = list_drives();
    pick_drive(&drives, path).map(|d| d.fs.clone())
}

fn pick_drive<'a>(drives: &'a [Drive], path: &Path) -> Option<&'a Drive> {
    let root = volume_root(path).unwrap_or_else(|| path.to_path_buf());
    let root_c = root.to_string_lossy().to_lowercase();
    drives
        .iter()
        .filter(|d| {
            let m = d.mount.to_string_lossy().to_lowercase();
            root_c == m || root_c.starts_with(&m)
        })
        .max_by_key(|d| d.mount.as_os_str().len())
}

/// true si `child` esta dentro de `parent` (o es igual). Compara rutas ya normalizadas.
pub fn is_inside(parent: &Path, child: &Path) -> bool {
    let p = normalize(parent);
    let c = normalize(child);
    if p.is_empty() {
        return false;
    }
    c == p || c.starts_with(&format!("{}\\", p.trim_end_matches('\\')))
}

/// Normaliza una ruta a texto absoluto en minusculas, sin "." ni ".." al final.
pub fn normalize(path: &Path) -> String {
    let p = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raiz_de_volumen() {
        assert_eq!(
            volume_root(Path::new(r"D:\fotos\a.jpg")).unwrap().to_string_lossy(),
            r"D:\"
        );
        assert_eq!(volume_root(Path::new(r"C:\")).unwrap().to_string_lossy(), r"C:\");
    }

    #[test]
    fn mismo_disco() {
        assert!(same_volume(Path::new(r"C:\a\b"), Path::new(r"C:\x")));
        assert!(!same_volume(Path::new(r"C:\a"), Path::new(r"D:\a")));
    }

    #[test]
    fn dentro_de() {
        assert!(is_inside(Path::new(r"C:\datos"), Path::new(r"C:\datos\sub\f.txt")));
        assert!(is_inside(Path::new(r"C:\datos"), Path::new(r"C:\datos")));
        assert!(!is_inside(Path::new(r"C:\datos"), Path::new(r"C:\datos2\f.txt")));
    }
}
