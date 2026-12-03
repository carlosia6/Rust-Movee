//! Analisis: convierte "estas carpetas de origen + este destino + estas opciones"
//! en una lista concreta de archivos a tratar, con sus choques ya detectados.
//!
//! Esta fase NUNCA toca los archivos: solo mira.

use crate::config::{Conflict, Mode, Settings};
use crate::disk;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use walkdir::WalkDir;

/// Que se hara con un archivo concreto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Se escribira en el destino (no existia).
    Copiar,
    /// Se reemplaza el que ya habia.
    Sobrescribir,
    /// Se salta.
    Omitir,
    /// Se guarda con otro nombre.
    Renombrar,
}

impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Decision::Copiar => "Copiar",
            Decision::Sobrescribir => "Sobrescribir",
            Decision::Omitir => "Omitir",
            Decision::Renombrar => "Renombrar",
        }
    }
}

/// Estado de cada archivo durante y despues de la ejecucion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    Pendiente,
    Copiando,
    Hecho,
    Omitido,
    Simulado,
    Error(String),
}

impl EntryStatus {
    pub fn label(&self) -> String {
        match self {
            EntryStatus::Pendiente => "Pendiente".to_string(),
            EntryStatus::Copiando => "Copiando...".to_string(),
            EntryStatus::Hecho => "Hecho".to_string(),
            EntryStatus::Omitido => "Omitido".to_string(),
            EntryStatus::Simulado => "Simulado".to_string(),
            EntryStatus::Error(e) => format!("Error: {}", e),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub source: PathBuf,
    pub target: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub decision: Decision,
    /// El destino ya tenia un archivo con ese nombre.
    pub conflict: bool,
    /// Conflicto pendiente de que el usuario decida (politica = Preguntar).
    pub pending: bool,
    pub status: EntryStatus,
    /// Ruta relativa, solo para mostrar en la tabla.
    pub rel: String,
    /// Indice de la carpeta de origen de la que salio, dentro de `Plan::bases`.
    pub raiz: usize,
}

impl Entry {
    pub fn name(&self) -> String {
        self.source
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| self.source.to_string_lossy().to_string())
    }
}

/// Un enlace que se dejara en la ruta original al terminar de mover.
#[derive(Clone, Debug)]
pub struct LinkPlan {
    /// Ruta original que seguira funcionando (aqui se crea el enlace).
    pub source: PathBuf,
    /// Carpeta real donde quedaran los datos.
    pub target: PathBuf,
    /// Si no esta vacio, explica por que no se puede crear este enlace.
    pub motivo: String,
}

impl LinkPlan {
    pub fn posible(&self) -> bool {
        self.motivo.is_empty()
    }
}

/// Un enlace (junction o enlace simbolico) que hay DENTRO de una carpeta de origen.
#[derive(Clone, Debug)]
pub struct LinkItem {
    /// Ruta del enlace dentro del origen.
    pub source: PathBuf,
    /// Donde hay que recrearlo en el destino.
    pub target: PathBuf,
    /// A donde apunta hoy (puede ser una ruta relativa).
    pub apunta_a: PathBuf,
    /// true si es un junction de directorio (no hace falta permiso especial).
    pub es_junction: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub entries: Vec<Entry>,
    /// Enlaces que se crearan al terminar (solo al mover con la opcion activada).
    pub links: Vec<LinkPlan>,
    /// Enlaces encontrados dentro del origen, que se recrean en el destino.
    pub enlaces_internos: Vec<LinkItem>,
    /// Pares (carpeta de origen -> carpeta en el destino), para reubicar enlaces.
    pub bases: Vec<(PathBuf, PathBuf)>,
    /// Para cada base, true si NO existia antes de empezar (la creamos nosotros).
    pub bases_nuevas: Vec<bool>,
    /// true si la carpeta de destino elegida tampoco existia.
    pub destino_raiz_nuevo: bool,
    /// Subcarpetas encontradas en el origen (de mas profunda a menos), para limpiar vacias.
    pub dirs: Vec<PathBuf>,
    pub total_bytes: u64,
    pub total_files: u64,
    pub conflicts: usize,
    pub pending: usize,
    pub filtered_out: u64,
    pub dest_root: PathBuf,
    pub sources: Vec<PathBuf>,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
    pub same_volume: bool,
    pub free_at_dest: Option<u64>,
    pub insufficient_space: bool,
    /// Huella de la configuracion con la que se hizo este analisis.
    pub fingerprint: String,
}

impl Plan {
    pub fn files_to_do(&self) -> u64 {
        self.entries
            .iter()
            .filter(|e| e.decision != Decision::Omitir)
            .count() as u64
    }

    pub fn bytes_to_do(&self) -> u64 {
        self.entries
            .iter()
            .filter(|e| e.decision != Decision::Omitir)
            .map(|e| e.size)
            .sum()
    }

    /// Aplica la misma decision a todos los conflictos pendientes.
    pub fn resolve_all(&mut self, c: Conflict) {
        for e in self.entries.iter_mut().filter(|e| e.pending) {
            e.pending = false;
            e.decision = match c {
                Conflict::Preguntar => Decision::Sobrescribir,
                Conflict::Sobrescribir => Decision::Sobrescribir,
                Conflict::Omitir => Decision::Omitir,
                Conflict::Renombrar => {
                    e.target = unique_target(&e.target, &HashSet::new());
                    Decision::Renombrar
                }
            };
        }
        self.pending = 0;
    }
}

// ---------------------------------------------------------------------------
// Analisis
// ---------------------------------------------------------------------------

/// Construye el plan. Devuelve `Err` solo si la peticion no tiene sentido
/// (sin origen, sin destino, destino dentro del origen...).
pub fn build(sources: &[PathBuf], dest_root: &Path, s: &Settings, fingerprint: String) -> Result<Plan, String> {
    let mut plan = Plan {
        dest_root: dest_root.to_path_buf(),
        sources: sources.to_vec(),
        fingerprint,
        ..Default::default()
    };

    if sources.is_empty() {
        return Err("Anade al menos una carpeta o un archivo de origen.".to_string());
    }
    if dest_root.as_os_str().is_empty() {
        return Err("Elige la carpeta de destino.".to_string());
    }

    // --- Comprobaciones de seguridad ---
    let dest_norm = disk::normalize(dest_root);
    for src in sources {
        if !src.exists() {
            plan.warnings.push(format!("No existe el origen: {}", src.display()));
            continue;
        }
        if src.is_dir() {
            if disk::normalize(src) == dest_norm {
                return Err(format!(
                    "El origen y el destino son la misma carpeta ({}). Elige un destino distinto.",
                    src.display()
                ));
            }
            if disk::is_inside(src, dest_root) {
                return Err(format!(
                    "La carpeta de destino esta DENTRO del origen ({} esta dentro de {}). \
                     Eso haria que la app copiase lo que ella misma escribe. Elige otro destino.",
                    dest_root.display(),
                    src.display()
                ));
            }
        }
    }

    let dirs: Vec<PathBuf> = Vec::new();
    plan.dirs = dirs;

    let enlazar = s.link_back && s.mode == Mode::Mover;
    let mut taken: HashSet<String> = HashSet::new();
    let mut bases: Vec<(PathBuf, PathBuf)> = Vec::new(); // (origen, base en destino)
    let mut bases_nuevas: Vec<bool> = Vec::new();

    for src in sources {
        if !src.exists() {
            continue;
        }
        let src_is_dir = src.is_dir();
        let mut base = dest_root.to_path_buf();
        if !s.dest_subfolder.trim().is_empty() {
            base = base.join(sanitize_name(s.dest_subfolder.trim()));
        }
        // Para poder dejar un enlace, cada carpeta de origen necesita su PROPIA carpeta
        // en el destino: el enlace apuntara exactamente ahi.
        if src_is_dir && (s.include_root_folder || enlazar) {
            if let Some(name) = src.file_name() {
                base = base.join(name);
            }
        }
        if enlazar {
            if src_is_dir {
                plan.links.push(plan_de_enlace(src, &base, s));
            } else {
                plan.warnings.push(format!(
                    "{} es un archivo suelto: los enlaces solo valen para carpetas, \
                     asi que no se dejara enlace en su ubicacion original.",
                    src.display()
                ));
            }
        }
        let idx_raiz = bases.len();
        bases.push((src.clone(), base.clone()));
        bases_nuevas.push(std::fs::symlink_metadata(&base).is_err());

        if !src_is_dir {
            // Archivo suelto.
            if let Ok(md) = std::fs::metadata(src) {
                if !passes_filters(src, &md, s) {
                    plan.filtered_out += 1;
                    continue;
                }
                let target = base.join(src.file_name().unwrap_or_default());
                add_entry(&mut plan, src, target, &md, s, &mut taken, String::new(), idx_raiz);
            }
            continue;
        }

        // Carpeta: recorremos su contenido.
        let depth = if s.recurse {
            if s.max_depth == 0 {
                usize::MAX
            } else {
                s.max_depth
            }
        } else {
            1
        };

        let walker = WalkDir::new(src)
            .follow_links(false)
            .max_depth(depth)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                match e.metadata() {
                    Ok(md) => {
                        let (hidden, system) = hidden_system(&md);
                        !(s.skip_hidden && hidden) && !(s.skip_system && system)
                    }
                    Err(_) => true,
                }
            });

        for item in walker.filter_map(|e| e.ok()) {
            let path = item.path();
            if path == src {
                continue;
            }
            let rel = path.strip_prefix(src).unwrap_or(path).to_path_buf();

            // Enlaces (junctions o enlaces simbolicos) que hay DENTRO del origen: no se
            // atraviesan (para no duplicar datos), pero SI se recrean en el destino
            // apuntando a la nueva ubicacion. Sin esto se quedarian atras y la carpeta
            // de origen nunca quedaria vacia (y no se podria dejar el enlace).
            if item.file_type().is_symlink() {
                match std::fs::read_link(path) {
                    Ok(apunta_a) => {
                        let target = if s.flatten {
                            base.join(path.file_name().unwrap_or_default())
                        } else {
                            base.join(&rel)
                        };
                        plan.enlaces_internos.push(LinkItem {
                            source: path.to_path_buf(),
                            target,
                            apunta_a,
                            es_junction: crate::link::es_junction(path),
                        });
                    }
                    Err(e) => plan
                        .errors
                        .push(format!("No se pudo leer el enlace {}: {}", path.display(), e)),
                }
                continue;
            }
            if item.file_type().is_dir() {
                plan.dirs.push(path.to_path_buf());
                continue;
            }
            if !item.file_type().is_file() {
                continue;
            }
            let md = match item.metadata() {
                Ok(m) => m,
                Err(e) => {
                    plan.errors.push(format!("No se pudo leer {}: {}", path.display(), e));
                    continue;
                }
            };
            if !passes_filters(path, &md, s) {
                plan.filtered_out += 1;
                continue;
            }
            let target = if s.flatten {
                base.join(path.file_name().unwrap_or_default())
            } else {
                base.join(&rel)
            };
            let rel_show = rel.to_string_lossy().to_string();
            add_entry(&mut plan, path, target, &md, s, &mut taken, rel_show, idx_raiz);
        }
    }

    plan.bases = bases;
    plan.bases_nuevas = bases_nuevas;
    plan.destino_raiz_nuevo = std::fs::symlink_metadata(dest_root).is_err();

    if plan.entries.is_empty() && plan.errors.is_empty() {
        plan.warnings
            .push("No hay ningun archivo que cumplir la seleccion y los filtros actuales.".to_string());
    }

    // Carpetas: de la mas profunda a la menos, para poder borrarlas vacias en orden.
    plan.dirs.sort();
    plan.dirs.reverse();
    plan.dirs.dedup();

    plan.total_files = plan.entries.len() as u64;
    plan.total_bytes = plan.entries.iter().map(|e| e.size).sum();
    plan.conflicts = plan.entries.iter().filter(|e| e.conflict).count();
    plan.pending = plan.entries.iter().filter(|e| e.pending).count();

    // Espacio libre en el destino.
    let existing_ancestor = nearest_existing(dest_root);
    plan.free_at_dest = existing_ancestor.as_deref().and_then(disk::free_space);
    let needed = plan.bytes_to_do();
    if let Some(free) = plan.free_at_dest {
        if needed > free {
            plan.insufficient_space = true;
            plan.warnings.push(format!(
                "En el destino solo quedan {} y hacen falta {}. Libera espacio o reduce la seleccion.",
                crate::format::bytes(free),
                crate::format::bytes(needed)
            ));
        }
    }

    // Avisos utiles.
    if s.flatten && plan.entries.iter().any(|e| e.rel.contains('\\')) {
        plan.warnings.push(
            "Aplanar esta activado: los archivos de las subcarpetas se colocan todos en la misma \
             carpeta del destino y los nombres repetidos se resuelven segun la politica de conflictos."
                .to_string(),
        );
    }
    if enlazar && !s.include_root_folder && !plan.links.is_empty() {
        plan.warnings.push(
            "Para poder dejar los enlaces, cada carpeta de origen se guardara en su propia \
             carpeta dentro del destino (una subcarpeta con su mismo nombre)."
                .to_string(),
        );
    }
    for l in plan.links.iter().filter(|l| !l.posible()) {
        plan.warnings.push(format!(
            "No se dejara enlace en {}: {}.",
            l.source.display(),
            l.motivo
        ));
    }
    if s.mode == Mode::Mover && s.verify == crate::config::Verify::Ninguna {
        plan.warnings.push(
            "Vas a MOVER sin verificar: el original se borrara en cuanto termine cada copia. \
             Si quieres seguridad, elige verificar por SHA-256."
                .to_string(),
        );
    }
    if s.mode == Mode::Mover && !s.force_copy {
        let roots: HashSet<String> = sources
            .iter()
            .filter_map(|p| disk::volume_root(p))
            .map(|p| p.to_string_lossy().to_lowercase())
            .collect();
        plan.same_volume = roots.len() == 1 && roots.contains(&dest_norm_root(dest_root));
    } else {
        plan.same_volume = false;
    }

    Ok(plan)
}

fn dest_norm_root(dest: &Path) -> String {
    disk::volume_root(dest)
        .unwrap_or_else(|| dest.to_path_buf())
        .to_string_lossy()
        .to_lowercase()
}

#[allow(clippy::too_many_arguments)]
fn add_entry(
    plan: &mut Plan,
    source: &Path,
    target: PathBuf,
    md: &std::fs::Metadata,
    s: &Settings,
    taken: &mut HashSet<String>,
    rel: String,
    raiz: usize,
) {
    // El archivo ya esta en su sitio: no hay nada que hacer.
    if disk::normalize(source) == disk::normalize(&target) {
        plan.warnings
            .push(format!("Se omite {}: el origen y el destino son el mismo archivo.", source.display()));
        return;
    }

    let target_norm = disk::normalize(&target);
    let exists = target.exists() || taken.contains(&target_norm);

    let (decision, pending, final_target) = if !exists {
        (Decision::Copiar, false, target.clone())
    } else {
        match s.conflict {
            Conflict::Preguntar => (Decision::Sobrescribir, true, target.clone()),
            Conflict::Sobrescribir => (Decision::Sobrescribir, false, target.clone()),
            Conflict::Omitir => (Decision::Omitir, false, target.clone()),
            Conflict::Renombrar => {
                let t = unique_target(&target, taken);
                (Decision::Renombrar, false, t)
            }
        }
    };

    taken.insert(disk::normalize(&final_target));

    plan.entries.push(Entry {
        source: source.to_path_buf(),
        target: final_target,
        size: md.len(),
        modified: md.modified().ok(),
        decision,
        conflict: exists,
        pending,
        status: EntryStatus::Pendiente,
        rel,
        raiz,
    });
}

/// Decide si se puede dejar un enlace en `src` apuntando a `base`.
fn plan_de_enlace(src: &Path, base: &Path, s: &Settings) -> LinkPlan {
    let mut motivo = String::new();

    if src.parent().is_none() {
        motivo = "no se puede enlazar la raiz de un disco entero".to_string();
    }

    if motivo.is_empty() {
        if let Some(fs) = disk::file_system_of(src) {
            if !fs.to_uppercase().contains("NTFS") {
                motivo = format!(
                    "el disco de la ruta original usa {} y los enlaces de Windows necesitan NTFS \
                     (no exFAT, ni FAT32, ni una unidad de red)",
                    fs
                );
            }
        }
    }

    if motivo.is_empty() {
        if let Some(v) = disk::volume_root(base) {
            if v.to_string_lossy().starts_with(r"\\") {
                motivo =
                    "el destino esta en una carpeta de red y los enlaces locales no llegan ahi"
                        .to_string();
            }
        }
    }

    if motivo.is_empty() && !s.recurse {
        motivo = "con la opcion de entrar en subcarpetas desactivada quedarian archivos sin \
                  mover dentro del origen y el enlace los ocultaria"
            .to_string();
    }

    LinkPlan {
        source: src.to_path_buf(),
        target: base.to_path_buf(),
        motivo,
    }
}

/// Busca un nombre libre: "foto (1).jpg", "foto (2).jpg"...
pub fn unique_target(target: &Path, taken: &HashSet<String>) -> PathBuf {
    if !target.exists() && !taken.contains(&disk::normalize(target)) {
        return target.to_path_buf();
    }
    let parent = target.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "archivo".to_string());
    let ext = target.extension().map(|s| s.to_string_lossy().to_string());
    for i in 1..100_000u32 {
        let name = match &ext {
            Some(e) => format!("{} ({}).{}", stem, i, e),
            None => format!("{} ({})", stem, i),
        };
        let cand = parent.join(name);
        if !cand.exists() && !taken.contains(&disk::normalize(&cand)) {
            return cand;
        }
    }
    target.to_path_buf()
}

/// Sube por los padres hasta encontrar una carpeta que exista (para medir el espacio libre).
fn nearest_existing(path: &Path) -> Option<PathBuf> {
    let mut p = path.to_path_buf();
    loop {
        if p.exists() {
            return Some(p);
        }
        if !p.pop() {
            return None;
        }
    }
}

// ---------------------------------------------------------------------------
// Filtros
// ---------------------------------------------------------------------------

fn passes_filters(path: &Path, md: &std::fs::Metadata, s: &Settings) -> bool {
    if !md.is_file() {
        return false;
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    let (hidden, system) = hidden_system(md);
    let dot = name.starts_with('.');
    if s.skip_hidden && (hidden || dot) {
        return false;
    }
    if s.skip_system && system {
        return false;
    }

    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let inc = parse_list(&s.include_exts);
    if !inc.is_empty() && !inc.iter().any(|e| *e == ext) {
        return false;
    }
    let exc = parse_list(&s.exclude_exts);
    if !exc.is_empty() && exc.iter().any(|e| *e == ext) {
        return false;
    }

    if md.len() < s.min_bytes() || md.len() > s.max_bytes() {
        return false;
    }

    for pat in parse_list(&s.exclude_names) {
        if glob_match(&pat, &name.to_lowercase()) {
            return false;
        }
    }
    true
}

/// "jpg, PNG , mp4" -> ["jpg","png","mp4"]
pub fn parse_list(s: &str) -> Vec<String> {
    s.split(|c| c == ',' || c == ';' || c == '\n')
        .map(|x| x.trim().trim_start_matches('.').to_lowercase())
        .filter(|x| !x.is_empty())
        .collect()
}

/// Comodin sencillo e insensible a mayusculas: `*` cualquier cosa, `?` un caracter.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(windows)]
fn hidden_system(md: &std::fs::Metadata) -> (bool, bool) {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    let a = md.file_attributes();
    (
        a & FILE_ATTRIBUTE_HIDDEN != 0,
        a & FILE_ATTRIBUTE_SYSTEM != 0,
    )
}

#[cfg(not(windows))]
fn hidden_system(_md: &std::fs::Metadata) -> (bool, bool) {
    (false, false)
}

/// Quita caracteres que Windows no admite en un nombre de carpeta.
pub fn sanitize_name(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect::<String>()
        .trim()
        .to_string()
}

// ---------------------------------------------------------------------------
// Despues de mover: que se puede quitar de la lista y como volver atras
// ---------------------------------------------------------------------------

/// Indices (en `Plan::bases`) de las carpetas de origen que se movieron ENTERAS y
/// sin ningun problema: todos sus archivos acabaron en el destino.
pub fn fuentes_completadas(plan: &Plan, statuses: &[EntryStatus]) -> Vec<usize> {
    let mut completas = Vec::new();
    for r in 0..plan.bases.len() {
        let mut tiene_archivos = false;
        let mut bien = true;
        for (i, e) in plan.entries.iter().enumerate() {
            if e.raiz != r {
                continue;
            }
            tiene_archivos = true;
            let st = statuses.get(i).cloned().unwrap_or(EntryStatus::Pendiente);
            if st != EntryStatus::Hecho {
                bien = false;
                break;
            }
        }
        if tiene_archivos && bien {
            completas.push(r);
        }
    }
    completas
}

/// Prepara la vuelta atras: entradas para devolver al origen lo que ya se movio, y
/// una lista de cosas que no se pueden deshacer (para poder explicarlo).
pub fn plan_de_vuelta(plan: &Plan, statuses: &[EntryStatus]) -> (Vec<Entry>, Vec<String>) {
    let mut entradas = Vec::new();
    let mut avisos = Vec::new();
    for (i, e) in plan.entries.iter().enumerate() {
        let st = statuses.get(i).cloned().unwrap_or(EntryStatus::Pendiente);
        if st != EntryStatus::Hecho {
            continue;
        }
        if std::fs::symlink_metadata(&e.target).is_err() {
            avisos.push(format!("Ya no esta en el destino: {}", e.target.display()));
            continue;
        }
        if std::fs::symlink_metadata(&e.source).is_ok() {
            avisos.push(format!(
                "No se toca: en el origen ya hay algo llamado {}",
                e.source.display()
            ));
            continue;
        }
        entradas.push(Entry {
            source: e.target.clone(),
            target: e.source.clone(),
            size: e.size,
            modified: e.modified,
            decision: Decision::Copiar,
            conflict: false,
            pending: false,
            status: EntryStatus::Pendiente,
            rel: e.rel.clone(),
            raiz: e.raiz,
        });
    }
    (entradas, avisos)
}

/// Quita los enlaces (junctions) que el movimiento dejo en la ruta original.
///
/// Hay que quitarlos ANTES de devolver los archivos: mientras existan, la ruta
/// original "ya tiene algo" y no se podria escribir ahi. Solo se quitan enlaces que
/// apunten exactamente al destino de este movimiento.
pub fn quitar_enlaces_de_la_ruta_original(plan: &Plan) -> usize {
    let mut quitados = 0;
    for l in &plan.links {
        if !l.posible() || !crate::link::es_enlace(&l.source) {
            continue;
        }
        let apunta_bien = crate::link::destino_del_enlace(&l.source)
            .map(|d| {
                crate::disk::normalize(&PathBuf::from(d)) == crate::disk::normalize(&l.target)
            })
            .unwrap_or(false);
        if apunta_bien && std::fs::remove_dir(&l.source).is_ok() {
            quitados += 1;
        }
    }
    quitados
}

/// Carpetas del destino que pueden quedar vacias al devolver los archivos (de la mas
/// profunda a la menos, para poder quitarlas en orden).
pub fn carpetas_del_destino(entradas: &[Entry], plan: &Plan) -> Vec<PathBuf> {
    let mut conjunto: HashSet<PathBuf> = HashSet::new();
    for e in entradas {
        let mut actual = e.source.parent().map(|p| p.to_path_buf());
        while let Some(d) = actual {
            let es_base = plan.bases.iter().any(|(_, base)| base == &d);
            conjunto.insert(d.clone());
            if es_base {
                break;
            }
            actual = d.parent().map(|p| p.to_path_buf());
        }
    }
    let mut v: Vec<PathBuf> = conjunto.into_iter().collect();
    v.sort();
    v.reverse();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comodines() {
        assert!(glob_match("*.tmp", "basura.tmp"));
        assert!(glob_match("foto?.jpg", "foto1.jpg"));
        assert!(glob_match("*cache*", "mi_cache_vieja"));
        assert!(!glob_match("*.tmp", "basura.txt"));
        assert!(glob_match("*", "lo que sea"));
        assert!(!glob_match("a*b", "ab_c"));
    }

    #[test]
    fn listas() {
        assert_eq!(parse_list("jpg, .PNG ;; mp4"), vec!["jpg", "png", "mp4"]);
        assert!(parse_list("   ").is_empty());
    }

    #[test]
    fn nombres_unicos() {
        let t = HashSet::new();
        let p = PathBuf::from(r"C:\no\existe\archivo_xyz.txt");
        assert_eq!(unique_target(&p, &t), p);
    }

    #[test]
    fn saneado() {
        assert_eq!(sanitize_name("mi:carpeta*?"), "micarpeta");
    }
    fn entrada(src: &str, dst: &str, raiz: usize) -> Entry {
        Entry {
            source: PathBuf::from(src),
            target: PathBuf::from(dst),
            size: 1,
            modified: None,
            decision: Decision::Copiar,
            conflict: false,
            pending: false,
            status: EntryStatus::Pendiente,
            rel: String::new(),
            raiz,
        }
    }

    #[test]
    fn sabe_que_fuentes_se_completaron() {
        let plan = Plan {
            bases: vec![
                (PathBuf::from("C:\\a"), PathBuf::from("D:\\a")),
                (PathBuf::from("C:\\b"), PathBuf::from("D:\\b")),
            ],
            entries: vec![
                entrada("C:\\a\\1", "D:\\a\\1", 0),
                entrada("C:\\a\\2", "D:\\a\\2", 0),
                entrada("C:\\b\\1", "D:\\b\\1", 1),
            ],
            ..Default::default()
        };

        // La segunda carpeta fallo: solo la primera se da por completada.
        let mut statuses = vec![
            EntryStatus::Hecho,
            EntryStatus::Hecho,
            EntryStatus::Error("fallo".to_string()),
        ];
        assert_eq!(fuentes_completadas(&plan, &statuses), vec![0]);

        // Si todo va bien, las dos.
        statuses[2] = EntryStatus::Hecho;
        assert_eq!(fuentes_completadas(&plan, &statuses), vec![0, 1]);

        // Un aviso/omision no cuenta como completada.
        statuses[1] = EntryStatus::Omitido;
        assert_eq!(fuentes_completadas(&plan, &statuses), vec![1]);
    }
}
