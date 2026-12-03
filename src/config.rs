//! Configuracion de Rust-Movee: que se hace, como y donde se guarda.
//!
//! Todo se persiste en `%APPDATA%\RustMovee\config.json` para que la app recuerde
//! tus ajustes entre sesiones.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Enumeraciones de opciones (cada una lleva su texto de ayuda en espanol)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// Mueve: copia y borra el original (o lo renombra si es el mismo disco).
    Mover,
    /// Copia: el original se queda donde esta.
    Copiar,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Mover, Mode::Copiar];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Mover => "Mover",
            Mode::Copiar => "Copiar",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            Mode::Mover => {
                "Los archivos pasan al destino y se borran del origen. \
                 Si origen y destino estan en el MISMO disco, el cambio es instantaneo \
                 (solo se reubican). Si estan en discos DISTINTOS, se copian y despues \
                 se borra el original."
            }
            Mode::Copiar => {
                "Se crea una copia en el destino y el original NO se toca. \
                 Util para hacer respaldos o para comprobar antes de borrar nada."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verify {
    /// No verifica: lo mas rapido.
    Ninguna,
    /// Compara el tamano del original y de la copia.
    Tamano,
    /// Compara el hash SHA-256 byte a byte: lo mas seguro.
    Sha256,
}

impl Verify {
    pub const ALL: [Verify; 3] = [Verify::Ninguna, Verify::Tamano, Verify::Sha256];

    pub fn label(self) -> &'static str {
        match self {
            Verify::Ninguna => "Sin verificar (mas rapido)",
            Verify::Tamano => "Verificar tamano",
            Verify::Sha256 => "Verificar SHA-256 (mas seguro)",
        }
    }


    pub fn desc(self) -> &'static str {
        match self {
            Verify::Ninguna => {
                "Copia los bytes y confia en el disco. Es lo mas rapido, pero si un \
                 archivo sale danado no te enteraras."
            }
            Verify::Tamano => {
                "Comprueba que la copia ocupa exactamente lo mismo que el original. \
                 Rapido y detecta copias truncadas."
            }
            Verify::Sha256 => {
                "Calcula el SHA-256 del original y de la copia y los compara. Es la \
                 unica verificacion que detecta errores de datos, a cambio de leer \
                 dos veces los archivos (mas lento). RECOMENDADO al mover entre discos."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Conflict {
    /// Preguntar antes de empezar (resuelves los choques en la tabla).
    Preguntar,
    Sobrescribir,
    Omitir,
    Renombrar,
}

impl Conflict {
    pub const ALL: [Conflict; 4] = [
        Conflict::Preguntar,
        Conflict::Sobrescribir,
        Conflict::Omitir,
        Conflict::Renombrar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Conflict::Preguntar => "Preguntar (uno por uno)",
            Conflict::Sobrescribir => "Sobrescribir el destino",
            Conflict::Omitir => "Omitir (no tocar el destino)",
            Conflict::Renombrar => "Renombrar la copia",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Conflict::Preguntar => "Preguntar",
            Conflict::Sobrescribir => "Sobrescribir",
            Conflict::Omitir => "Omitir",
            Conflict::Renombrar => "Renombrar",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            Conflict::Preguntar => {
                "Antes de empezar se analiza todo y los archivos que ya existen en el \
                 destino se marcan; tu decides que hacer con cada uno (o aplicas la \
                 misma decision a todos)."
            }
            Conflict::Sobrescribir => {
                "Si el archivo ya existe en el destino, se reemplaza por el del origen. \
                 El contenido anterior del destino se pierde."
            }
            Conflict::Omitir => {
                "Si el archivo ya existe en el destino, se salta: el destino se queda \
                 como esta y el original tampoco se borra."
            }
            Conflict::Renombrar => {
                "Si el archivo ya existe, la copia se guarda con otro nombre: \
                 \"foto (1).jpg\", \"foto (2).jpg\"... Nada se pierde."
            }
        }
    }
}

/// Ajustes predefinidos de un clic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Rapido,
    Seguro,
    Respaldo,
    Sincronizar,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::Rapido,
        Preset::Seguro,
        Preset::Respaldo,
        Preset::Sincronizar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Rapido => "Rapido",
            Preset::Seguro => "Seguro",
            Preset::Respaldo => "Respaldo",
            Preset::Sincronizar => "Sincronizar",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            Preset::Rapido => "Mover sin verificar y sobrescribiendo. Lo mas veloz.",
            Preset::Seguro => "Mover verificando SHA-256, preguntando si hay choques y solo anadiendo lo que falta.",
            Preset::Respaldo => "Copiar (sin borrar el origen) verificando SHA-256 y renombrando si hay choques.",
            Preset::Sincronizar => "Copiar verificando tamano, omitiendo lo que ya existe y borrando carpetas vacias del origen.",
        }
    }

    pub fn apply(self, s: &mut Settings) {
        match self {
            Preset::Rapido => {
                s.mode = Mode::Mover;
                s.verify = Verify::Ninguna;
                s.conflict = Conflict::Sobrescribir;
                s.retries = 1;
            }
            Preset::Seguro => {
                s.mode = Mode::Mover;
                s.verify = Verify::Sha256;
                s.conflict = Conflict::Preguntar;
                s.preserve_timestamps = true;
                s.retries = 3;
                s.delete_empty_dirs = true;
            }
            Preset::Respaldo => {
                s.mode = Mode::Copiar;
                s.verify = Verify::Sha256;
                s.conflict = Conflict::Renombrar;
                s.preserve_timestamps = true;
                s.retries = 3;
            }
            Preset::Sincronizar => {
                s.mode = Mode::Copiar;
                s.verify = Verify::Tamano;
                s.conflict = Conflict::Omitir;
                s.preserve_timestamps = true;
                s.delete_empty_dirs = true;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Configuracion completa
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // --- Que hacer ---
    pub mode: Mode,
    pub verify: Verify,
    pub conflict: Conflict,
    /// Al mover: dejar en la ruta original un enlace (junction) a la carpeta nueva,
    /// para que la ruta antigua siga funcionando aunque los datos esten en otro disco.
    pub link_back: bool,

    // --- Estructura del destino ---
    /// Meter el contenido dentro de una subcarpeta del destino.
    pub dest_subfolder: String,
    /// Crear tambien la carpeta de origen dentro del destino.
    pub include_root_folder: bool,
    /// Aplanar: no recrear las subcarpetas, todo en el mismo sitio.
    pub flatten: bool,

    // --- Que archivos entran ---
    pub recurse: bool,
    /// 0 = sin limite.
    pub max_depth: usize,
    /// Lista separada por comas; vacio = todos, p.ej. "jpg,png,mp4".
    pub include_exts: String,
    pub exclude_exts: String,
    pub min_size_mb: f64,
    /// 0 = sin limite.
    pub max_size_mb: f64,
    pub skip_hidden: bool,
    pub skip_system: bool,
    /// Patrones separados por comas, p.ej. "*.tmp,desktop.ini,cache*".
    pub exclude_names: String,

    // --- Despues de copiar ---
    pub preserve_timestamps: bool,
    /// Al mover: borrar las carpetas del origen que queden vacias.
    pub delete_empty_dirs: bool,
    /// Enviar el original a la Papelera de reciclaje en vez de borrarlo del todo.
    pub use_recycle_bin: bool,

    // --- Rendimiento y errores ---
    pub buffer_kb: usize,
    /// 0 = sin limite.
    pub speed_limit_mbps: f64,
    /// Reintentos por archivo si falla la lectura o la escritura (util con USB).
    pub retries: u32,
    pub retry_delay_ms: u64,
    /// Copiar aunque sea el mismo disco (fuerza el camino copiar+borrar).
    pub force_copy: bool,

    // --- Seguridad y registro ---
    /// Simulacion: analiza y muestra lo que haria, sin tocar nada.
    pub dry_run: bool,
    pub write_log: bool,
    pub log_path: String,
    /// Analizar solo cuando pulses el boton (si no, se analiza al cambiar algo).
    pub auto_analyze: bool,

    // --- Apariencia ---
    pub dark_theme: bool,
    /// No volver a preguntar por los permisos de administrador al arrancar.
    pub no_preguntar_admin: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Mover,
            verify: Verify::Tamano,
            conflict: Conflict::Preguntar,
            link_back: false,

            dest_subfolder: String::new(),
            include_root_folder: false,
            flatten: false,

            recurse: true,
            max_depth: 0,
            include_exts: String::new(),
            exclude_exts: "tmp,temp,part".to_string(),
            min_size_mb: 0.0,
            max_size_mb: 0.0,
            skip_hidden: false,
            skip_system: false,
            exclude_names: String::new(),

            preserve_timestamps: true,
            delete_empty_dirs: true,
            use_recycle_bin: false,

            buffer_kb: 4096,
            speed_limit_mbps: 0.0,
            retries: 2,
            retry_delay_ms: 500,
            force_copy: false,

            dry_run: false,
            write_log: false,
            log_path: default_log_path().to_string_lossy().to_string(),
            auto_analyze: true,

            dark_theme: true,
            no_preguntar_admin: false,
        }
    }
}

impl Settings {
    /// Tamano de buffer efectivo en bytes (entre 4 KB y 64 MB).
    pub fn buffer_bytes(&self) -> usize {
        (self.buffer_kb.clamp(4, 65536)) * 1024
    }

    /// Limite de velocidad en bytes/s (0 = sin limite).
    pub fn speed_limit_bps(&self) -> f64 {
        if self.speed_limit_mbps <= 0.0 {
            0.0
        } else {
            self.speed_limit_mbps * 1024.0 * 1024.0
        }
    }

    pub fn min_bytes(&self) -> u64 {
        (self.min_size_mb.max(0.0) * 1024.0 * 1024.0) as u64
    }

    pub fn max_bytes(&self) -> u64 {
        if self.max_size_mb <= 0.0 {
            u64::MAX
        } else {
            (self.max_size_mb * 1024.0 * 1024.0) as u64
        }
    }

    /// Huella de la configuracion, para saber si el analisis quedo desactualizado.
    pub fn fingerprint(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// Guardar / cargar
// ---------------------------------------------------------------------------

/// Carpeta de datos de la app: `%APPDATA%\RustMovee` (o la actual si no hay APPDATA).
pub fn data_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata).join("RustMovee")
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn default_log_path() -> PathBuf {
    data_dir().join("rust-movee.log")
}

impl Settings {
    pub fn load() -> Self {
        let path = config_path();
        match std::fs::read_to_string(&path) {
            Ok(txt) => serde_json::from_str(&txt).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Guarda la configuracion; devuelve un mensaje de error si no pudo.
    pub fn save(&self) -> Result<(), String> {
        let dir = data_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("No se pudo crear {}: {}", dir.display(), e))?;
        let txt = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(config_path(), txt).map_err(|e| format!("No se pudo guardar la configuracion: {}", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limites() {
        let mut s = Settings::default();
        assert_eq!(s.buffer_bytes(), 4 * 1024 * 1024);
        s.buffer_kb = 1;
        assert_eq!(s.buffer_bytes(), 4 * 1024);
        s.buffer_kb = 999_999;
        assert_eq!(s.buffer_bytes(), 64 * 1024 * 1024);
        assert_eq!(s.max_bytes(), u64::MAX);
        s.max_size_mb = 2.0;
        assert_eq!(s.max_bytes(), 2 * 1024 * 1024);
    }

    #[test]
    fn ida_y_vuelta_json() {
        let mut s = Settings::default();
        s.mode = Mode::Copiar;
        s.verify = Verify::Sha256;
        let txt = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&txt).unwrap();
        assert_eq!(back.mode, Mode::Copiar);
        assert_eq!(back.verify, Verify::Sha256);
    }

    #[test]
    fn campos_que_faltan_toman_el_valor_por_defecto() {
        // Un JSON viejo, sin los campos nuevos, debe seguir cargando.
        let s: Settings = serde_json::from_str(r#"{"mode":"Copiar"}"#).unwrap();
        assert_eq!(s.mode, Mode::Copiar);
        assert_eq!(s.buffer_kb, 4096);
    }

    #[test]
    fn presets_no_se_pisan() {
        let mut s = Settings::default();
        Preset::Respaldo.apply(&mut s);
        assert_eq!(s.mode, Mode::Copiar);
        assert_eq!(s.conflict, Conflict::Renombrar);
    }
}
