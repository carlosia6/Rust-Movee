//! Motor de Rust-Movee: ejecuta el plan (copiar / mover / verificar) en un hilo aparte,
//! informando del progreso y atendiendo a Pausar y Cancelar.
//!
//! Reglas de seguridad del motor:
//!  * Nada se escribe directamente sobre el archivo final: se copia a un temporal en la
//!    misma carpeta y solo se renombra cuando la copia ya esta completa y verificada.
//!    Asi, cancelar o fallar a medias nunca deja un archivo a medias en el destino.
//!  * El original SOLO se borra despues de que la copia este en su sitio y verificada.
//!  * Si el origen y el destino estan en el mismo disco, mover es un simple renombrado.

use crate::config::{Mode, Settings, Verify};
use crate::plan::{Decision, EntryStatus, Plan};
use sha2::{Digest, Sha256};
use std::fs::{File, FileTimes, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};


const MAX_LOG: usize = 4000;

// ---------------------------------------------------------------------------
// Estado compartido entre el motor y la interfaz
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Inactivo,
    Analizando,
    Ejecutando,
    Pausado,
    Terminado,
    Cancelado,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Inactivo => "Listo",
            Phase::Analizando => "Analizando...",
            Phase::Ejecutando => "Trabajando...",
            Phase::Pausado => "En pausa",
            Phase::Terminado => "Terminado",
            Phase::Cancelado => "Cancelado",
        }
    }

    pub fn running(self) -> bool {
        matches!(self, Phase::Analizando | Phase::Ejecutando | Phase::Pausado)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Aviso,
    Error,
}

impl Level {
    pub fn tag(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Ok => "OK",
            Level::Aviso => "AVISO",
            Level::Error => "ERROR",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub t: String,
    pub level: Level,
    pub msg: String,
}

#[derive(Clone, Debug)]
pub struct RunState {
    pub phase: Phase,
    pub total_files: u64,
    pub done_files: u64,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub current: String,
    pub speed: f64,
    pub elapsed: f64,
    pub eta: Option<f64>,
    pub ok: u64,
    pub skipped: u64,
    pub failed: u64,
    /// Avisos emitidos durante la ejecucion (si hay alguno, algo no salio perfecto).
    pub avisos: u64,
    /// Enlaces creados en la ruta original.
    pub enlaces_creados: u64,
    /// Enlaces en la ruta original que el analisis daba por posibles.
    pub enlaces_previstos: u64,
    /// Enlaces que no se pudieron crear o recrear.
    pub enlaces_fallidos: u64,
    pub message: String,
    pub log: Vec<LogLine>,
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            phase: Phase::Inactivo,
            total_files: 0,
            done_files: 0,
            total_bytes: 0,
            done_bytes: 0,
            current: String::new(),
            speed: 0.0,
            elapsed: 0.0,
            eta: None,
            ok: 0,
            skipped: 0,
            failed: 0,
            avisos: 0,
            enlaces_creados: 0,
            enlaces_previstos: 0,
            enlaces_fallidos: 0,
            message: String::new(),
            log: Vec::new(),
        }
    }
}

/// Todo lo que la interfaz lee mientras el motor trabaja.
pub struct Shared {
    pub st: Mutex<RunState>,
    pub status: RwLock<Vec<EntryStatus>>,
    pub cancel: AtomicBool,
    pub pause: AtomicBool,
    /// Pregunta pendiente (archivo abierto en otro programa) y su respuesta.
    pub pregunta: Mutex<Option<Pregunta>>,
    ctx: Mutex<Option<egui::Context>>,
    last_repaint: Mutex<Instant>,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            st: Mutex::new(RunState::default()),
            status: RwLock::new(Vec::new()),
            cancel: AtomicBool::new(false),
            pause: AtomicBool::new(false),
            pregunta: Mutex::new(None),
            ctx: Mutex::new(None),
            last_repaint: Mutex::new(Instant::now() - Duration::from_secs(1)),
        })
    }

    pub fn attach(&self, ctx: egui::Context) {
        *self.ctx.lock().unwrap() = Some(ctx);
    }

    /// Pide a la ventana que se repinte, como mucho 10 veces por segundo.
    pub fn touch(&self) {
        let mut last = self.last_repaint.lock().unwrap();
        if last.elapsed() >= Duration::from_millis(100) {
            *last = Instant::now();
            if let Some(ctx) = self.ctx.lock().unwrap().as_ref() {
                ctx.request_repaint();
            }
        }
    }

    /// Fuerza un repintado inmediato (cambios de estado importantes).
    pub fn touch_now(&self) {
        *self.last_repaint.lock().unwrap() = Instant::now();
        if let Some(ctx) = self.ctx.lock().unwrap().as_ref() {
            ctx.request_repaint();
        }
    }

    pub fn snapshot(&self) -> RunState {
        self.st.lock().unwrap().clone()
    }

    pub fn set_phase(&self, phase: Phase) {
        self.st.lock().unwrap().phase = phase;
        self.touch_now();
    }


    /// Anade una linea al registro visible en la interfaz.
    pub fn log(&self, level: Level, msg: impl Into<String>) {
        let line = LogLine {
            t: chrono::Local::now().format("%H:%M:%S").to_string(),
            level,
            msg: msg.into(),
        };
        {
            let mut st = self.st.lock().unwrap();
            if level == Level::Aviso {
                st.avisos += 1;
            }
            st.log.push(line.clone());
            if st.log.len() > MAX_LOG {
                let extra = st.log.len() - MAX_LOG;
                st.log.drain(0..extra);
            }
        }
        self.touch();
    }

    pub fn reset(&self, total_files: u64, total_bytes: u64, status: Vec<EntryStatus>) {
        let mut st = self.st.lock().unwrap();
        let log = std::mem::take(&mut st.log);
        *st = RunState {
            phase: Phase::Inactivo,
            total_files,
            total_bytes,
            log,
            ..Default::default()
        };
        drop(st);
        *self.status.write().unwrap() = status;
        *self.pregunta.lock().unwrap() = None;
        self.cancel.store(false, Ordering::SeqCst);
        self.pause.store(false, Ordering::SeqCst);
        self.touch_now();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.pause.store(false, Ordering::SeqCst);
        self.touch_now();
    }

    pub fn set_pause(&self, paused: bool) {
        self.pause.store(paused, Ordering::SeqCst);
        let mut st = self.st.lock().unwrap();
        if paused && st.phase == Phase::Ejecutando {
            st.phase = Phase::Pausado;
        } else if !paused && st.phase == Phase::Pausado {
            st.phase = Phase::Ejecutando;
        }
        drop(st);
        self.touch_now();
    }
}

// ---------------------------------------------------------------------------
// Errores internos
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum CopyError {
    Cancelado,
    Fallo(String),
}


fn fallo<E: std::fmt::Display>(e: E) -> CopyError {
    CopyError::Fallo(e.to_string())
}

/// Aviso extra cuando Windows deniega el acceso: es lo tipico si el programa no se
/// esta ejecutando como administrador, o si otro programa tiene el archivo abierto.
const PISTA_ADMIN: &str = " [acceso denegado: cierra el programa que este usando el archivo, o ejecuta Rust-Movee como administrador (boton de la barra superior)]";

fn pista_para(e: &std::io::Error) -> &'static str {
    if e.raw_os_error() == Some(5) || e.kind() == std::io::ErrorKind::PermissionDenied {
        PISTA_ADMIN
    } else {
        ""
    }
}

// ---------------------------------------------------------------------------
// Arranque del motor
// ---------------------------------------------------------------------------

/// Lanza el motor en su propio hilo y devuelve el manejador del hilo.
pub fn spawn(plan: Plan, settings: Settings, shared: Arc<Shared>) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("rust-movee-motor".to_string())
        .spawn(move || run(plan, settings, shared))
        .expect("no se pudo crear el hilo del motor")
}

/// Version para pruebas: ejecuta y espera a que termine.
pub fn run_blocking(plan: Plan, settings: Settings, shared: Arc<Shared>) {
    run(plan, settings, shared)
}

fn run(plan: Plan, s: Settings, shared: Arc<Shared>) {
    let statuses: Vec<EntryStatus> = plan.entries.iter().map(|e| e.status.clone()).collect();
    shared.reset(plan.files_to_do(), plan.bytes_to_do(), statuses);
    shared.set_phase(Phase::Ejecutando);

    let mut runner = Runner::new(&s, &shared, plan.entries.len());
    runner.log(
        Level::Info,
        format!(
            "=== {} | {} archivos | {} | destino: {} ===",
            if s.dry_run { "SIMULACION" } else { "INICIO" },
            plan.files_to_do(),
            crate::format::bytes(plan.bytes_to_do()),
            plan.dest_root.display()
        ),
    );
    if s.dry_run {
        runner.log(Level::Aviso, "Modo simulacion: no se va a modificar ni copiar nada.");
    }
    if plan.same_volume && s.mode == Mode::Mover && !s.force_copy {
        runner.log(
            Level::Info,
            "Origen y destino estan en el mismo disco: mover es un renombrado instantaneo.",
        );
    }

    let mut cancelled = false;

    for i in 0..plan.entries.len() {
        if shared.is_cancelled() {
            cancelled = true;
            break;
        }
        let outcome = runner.process(&plan, i, &s);
        match outcome {
            Outcome::Cancelled => {
                cancelled = true;
                break;
            }
            _ => {}
        }
    }

    // 1) Enlaces que habia DENTRO del origen (junctions tipo Laravel storage:link,
    //    enlaces simbolicos): se recrean en el destino y se quitan del origen.
    //    Va antes de limpiar carpetas porque hasta quitarlos no quedan vacias.
    if !cancelled && !s.dry_run {
        runner.recrear_enlaces_internos(&plan);
    }

    // 2) Limpiar carpetas vacias del origen (solo al mover). Si se van a dejar enlaces,
    //    hay que dejarlas limpias de todas formas para poder sustituirlas.
    if !cancelled && !s.dry_run && s.mode == Mode::Mover && (s.delete_empty_dirs || s.link_back) {
        runner.limpiar_carpetas_vacias(&plan);
    }

    // 3) Enlaces en la ruta original (solo al mover y con la opcion activada).
    if !cancelled && !s.dry_run {
        runner.crear_enlaces(&plan);
    }

    runner.finish(cancelled);
}

/// Que hacer cuando un archivo esta abierto en otro programa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Respuesta {
    /// Cerrar el programa y volver a intentarlo.
    CerrarYReintentar,
    /// Dejar ese archivo sin mover y seguir con los demas.
    Omitir,
    /// Parar la operacion.
    Cancelar,
}

/// Pregunta pendiente de responder desde la interfaz.
#[derive(Clone, Debug)]
pub struct Pregunta {
    pub archivo: PathBuf,
    pub procesos: Vec<crate::procesos::Proceso>,
    pub respuesta: Option<Respuesta>,
}

enum Outcome {
    Done,
    Skipped,
    Simulated,
    Cancelled,
    Failed,
}

// ---------------------------------------------------------------------------
// Ejecutor
// ---------------------------------------------------------------------------

struct Runner<'a> {
    s: &'a Settings,
    shared: &'a Arc<Shared>,
    done_bytes: u64,
    meter: SpeedMeter,
    last_pub: Instant,
    log_file: Option<BufWriter<File>>,
    started: Instant,
    tmp_seq: u64,
    /// Enlaces creados en la ruta original (la opcion "dejar la ruta original funcionando").
    enlaces_original: u64,
    /// Enlaces que habia dentro del origen y se recrearon en el destino.
    enlaces_internos: u64,
    /// Enlaces que no se pudieron recrear.
    enlaces_fallidos: u64,
    /// Enlaces en la ruta original que el analisis daba por posibles.
    enlaces_previstos: u64,
}

impl<'a> Runner<'a> {
    fn new(s: &'a Settings, shared: &'a Arc<Shared>, _entries: usize) -> Self {
        let log_file = if s.write_log && !s.log_path.trim().is_empty() {
            let path = PathBuf::from(s.log_path.trim());
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .ok()
                .map(BufWriter::new)
        } else {
            None
        };
        Self {
            s,
            shared,
            done_bytes: 0,
            meter: SpeedMeter::new(),
            last_pub: Instant::now(),
            log_file,
            started: Instant::now(),
            tmp_seq: 0,
            enlaces_original: 0,
            enlaces_internos: 0,
            enlaces_fallidos: 0,
            enlaces_previstos: 0,
        }
    }

    fn log(&mut self, level: Level, msg: impl Into<String>) {
        let msg = msg.into();
        if let Some(f) = self.log_file.as_mut() {
            let _ = writeln!(
                f,
                "[{}] {:<5} {}",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                level.tag(),
                msg
            );
            let _ = f.flush();
        }
        self.shared.log(level, msg);
    }

    fn set_status(&self, i: usize, st: EntryStatus) {
        if let Some(slot) = self.shared.status.write().unwrap().get_mut(i) {
            *slot = st;
        }
    }

    /// Publica el progreso (como mucho 10 veces por segundo).
    fn publish(&mut self, current: &str, force: bool) {
        if !force && self.last_pub.elapsed() < Duration::from_millis(100) {
            return;
        }
        self.last_pub = Instant::now();
        let elapsed = self.started.elapsed().as_secs_f64();
        let speed = self.meter.update(self.done_bytes, elapsed);
        let mut st = self.shared.st.lock().unwrap();
        st.done_bytes = self.done_bytes;
        st.current = current.to_string();
        st.speed = speed;
        st.elapsed = elapsed;
        st.eta = if speed > 0.0 && st.total_bytes > st.done_bytes {
            Some((st.total_bytes - st.done_bytes) as f64 / speed)
        } else {
            None
        };
        drop(st);
        self.shared.touch();
    }

    fn add_bytes(&mut self, n: u64) {
        self.done_bytes += n;
    }


    /// Si otro programa tiene abierto el archivo, se lo preguntamos al usuario.
    /// Devuelve None cuando nadie lo tiene abierto (seguimos con los reintentos).
    fn preguntar(&mut self, entry: &crate::plan::Entry) -> Option<Respuesta> {
        let procesos = crate::procesos::quien_lo_tiene_abierto(&entry.source);
        if procesos.is_empty() {
            return None;
        }
        let nombres: Vec<String> = procesos.iter().map(|p| p.descripcion()).collect();
        self.log(
            Level::Aviso,
            format!(
                "Windows no deja tocar {} porque lo tiene abierto: {}",
                entry.source.display(),
                nombres.join(", ")
            ),
        );
        {
            let mut p = self.shared.pregunta.lock().unwrap();
            *p = Some(Pregunta {
                archivo: entry.source.clone(),
                procesos,
                respuesta: None,
            });
        }
        self.shared.touch_now();

        let respuesta = loop {
            if self.shared.is_cancelled() {
                break Some(Respuesta::Cancelar);
            }
            let r = {
                let mut p = self.shared.pregunta.lock().unwrap();
                match p.as_mut() {
                    Some(q) => q.respuesta,
                    None => None,
                }
            };
            if let Some(r) = r {
                break Some(r);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        *self.shared.pregunta.lock().unwrap() = None;
        self.shared.touch_now();
        respuesta
    }

    /// Cierra los programas que tienen el archivo abierto y espera un momento.
    fn cerrar_los_que_lo_tienen(&mut self, entry: &crate::plan::Entry) {
        let procesos = crate::procesos::quien_lo_tiene_abierto(&entry.source);
        if procesos.is_empty() {
            return;
        }
        for p in procesos {
            if crate::procesos::ya_no_existe(p.pid) {
                continue;
            }
            self.log(
                Level::Info,
                format!("Cerrando {} para poder mover el archivo...", p.descripcion()),
            );
            match crate::procesos::cerrar_proceso(p.pid) {
                Ok(()) => self.log(
                    Level::Ok,
                    format!("{} se cerro. Se vuelve a intentar.", p.nombre),
                ),
                Err(e) => self.log(
                    Level::Aviso,
                    format!("No se pudo cerrar {}: {}", p.descripcion(), e),
                ),
            }
        }
        std::thread::sleep(Duration::from_millis(400));
    }

    /// Procesa un archivo del plan.
    fn process(&mut self, plan: &Plan, i: usize, s: &Settings) -> Outcome {
        let entry = &plan.entries[i];
        if self.shared.is_cancelled() {
            return Outcome::Cancelled;
        }
        if entry.decision == Decision::Omitir {
            self.set_status(i, EntryStatus::Omitido);
            self.shared.st.lock().unwrap().skipped += 1;
            self.shared.st.lock().unwrap().done_files += 1;
            self.log(
                Level::Aviso,
                format!("Omitido (ya existia en el destino): {}", entry.source.display()),
            );
            return Outcome::Skipped;
        }

        if s.dry_run {
            self.add_bytes(entry.size);
            self.set_status(i, EntryStatus::Simulado);
            {
                let mut st = self.shared.st.lock().unwrap();
                st.ok += 1;
                st.done_files += 1;
            }
            self.publish(&entry.name(), false);
            return Outcome::Simulated;
        }

        self.set_status(i, EntryStatus::Copiando);
        self.publish(&entry.name(), false);

        let mut attempt = 0u32;
        let mut preguntado = false;
        loop {
            match self.intentar(entry, s, i) {
                Ok(()) => {
                    self.set_status(i, EntryStatus::Hecho);
                    {
                        let mut st = self.shared.st.lock().unwrap();
                        st.ok += 1;
                        st.done_files += 1;
                    }
                    self.publish(&entry.name(), false);
                    return Outcome::Done;
                }
                Err(CopyError::Cancelado) => {
                    self.set_status(i, EntryStatus::Pendiente);
                    self.log(
                        Level::Aviso,
                        format!("Cancelado a mitad: {}", entry.source.display()),
                    );
                    return Outcome::Cancelled;
                }
                Err(CopyError::Fallo(m)) => {
                    // Si otro programa lo tiene abierto, se pregunta al usuario una vez.
                    if !preguntado {
                        preguntado = true;
                        match self.preguntar(entry) {
                            Some(Respuesta::CerrarYReintentar) => {
                                self.cerrar_los_que_lo_tienen(entry);
                                continue;
                            }
                            Some(Respuesta::Omitir) => {
                                self.set_status(i, EntryStatus::Omitido);
                                {
                                    let mut st = self.shared.st.lock().unwrap();
                                    st.skipped += 1;
                                    st.done_files += 1;
                                }
                                self.log(
                                    Level::Aviso,
                                    format!(
                                        "Omitido: otro programa tiene abierto {}",
                                        entry.source.display()
                                    ),
                                );
                                return Outcome::Skipped;
                            }
                            Some(Respuesta::Cancelar) => {
                                self.set_status(i, EntryStatus::Pendiente);
                                self.log(
                                    Level::Aviso,
                                    format!(
                                        "Cancelado por el archivo en uso: {}",
                                        entry.source.display()
                                    ),
                                );
                                return Outcome::Cancelled;
                            }
                            None => {}
                        }
                    }
                    if attempt < s.retries {
                        attempt += 1;
                        self.log(
                            Level::Aviso,
                            format!(
                                "Fallo con {} ({}). Reintento {}/{}...",
                                entry.source.display(),
                                m,
                                attempt,
                                s.retries
                            ),
                        );
                        std::thread::sleep(Duration::from_millis(s.retry_delay_ms.clamp(0, 60_000)));
                        continue;
                    }
                    self.set_status(i, EntryStatus::Error(m.clone()));
                    {
                        let mut st = self.shared.st.lock().unwrap();
                        st.failed += 1;
                        st.done_files += 1;
                    }
                    self.log(Level::Error, format!("{} -> {}", entry.source.display(), m));
                    return Outcome::Failed;
                }
            }
        }
    }

    /// Un intento completo para un archivo.
    fn intentar(&mut self, entry: &crate::plan::Entry, s: &Settings, i: usize) -> Result<(), CopyError> {
        // 1) Camino rapido: mover dentro del mismo disco es solo renombrar.
        if s.mode == Mode::Mover && !s.force_copy && !s.use_recycle_bin {
            if let Some(parent) = entry.target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    fallo(format!("no se pudo crear {}: {}{}", parent.display(), e, pista_para(&e)))
                })?;
            }
            if crate::disk::same_volume(&entry.source, &entry.target) {
                if s.verify == Verify::Sha256 {
                    let h1 = hash_file(&entry.source, self.shared)?;
                    std::fs::rename(&entry.source, &entry.target)
                        .map_err(|e| fallo(format!("no se pudo mover: {}", e)))?;
                    let h2 = hash_file(&entry.target, self.shared)?;
                    if h1 != h2 {
                        return Err(fallo(
                            "el SHA-256 no coincide despues de mover: los datos podrian estar danados",
                        ));
                    }
                    self.add_bytes(entry.size);
                    self.touch_status(i, entry);
                    return Ok(());
                }
                match std::fs::rename(&entry.source, &entry.target) {
                    Ok(()) => {
                        self.add_bytes(entry.size);
                        self.touch_status(i, entry);
                        return Ok(());
                    }
                    Err(e) => {
                        // ERROR_NOT_SAME_DEVICE (17): en realidad son discos distintos.
                        let code = e.raw_os_error().unwrap_or(0);
                        if code != 17 {
                            return Err(fallo(format!("no se pudo mover: {}", e)));
                        }
                        // Seguimos por el camino de copiar + borrar.
                    }
                }
            }
        }

        // 2) Camino general: copiar a un temporal, verificar y renombrar.
        if let Some(parent) = entry.target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| fallo(format!("no se pudo crear {}: {}", parent.display(), e)))?;
        }
        self.tmp_seq += 1;
        let tmp = tmp_path(&entry.target, self.tmp_seq);

        let resultado = (|| -> Result<(), CopyError> {
            let src_hash = copy_stream(
                &entry.source,
                &tmp,
                s.buffer_bytes(),
                s.speed_limit_bps(),
                self.s.verify == Verify::Sha256,
                self.shared,
                |n| {
                    self.done_bytes += n;
                    Ok(())
                },
            )?;

            // Fechas originales.
            if s.preserve_timestamps {
                aplicar_fechas(&entry.source, &tmp);
            }

            // Verificacion.
            match s.verify {
                Verify::Ninguna => {}
                Verify::Tamano => {
                    let a = std::fs::metadata(&entry.source).map(|m| m.len()).unwrap_or(0);
                    let b = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
                    if a != b {
                        return Err(fallo(format!(
                            "el tamano no coincide (origen {}, copia {})",
                            crate::format::bytes(a),
                            crate::format::bytes(b)
                        )));
                    }
                }
                Verify::Sha256 => {
                    let h2 = hash_file(&tmp, self.shared)?;
                    if h2 != src_hash {
                        return Err(fallo("el SHA-256 de la copia no coincide con el original"));
                    }
                }
            }

            // Poner la copia en su sitio (reemplaza el destino si tocaba sobrescribir).
            std::fs::rename(&tmp, &entry.target).map_err(|e| {
                fallo(format!("no se pudo colocar la copia en su sitio: {}{}", e, pista_para(&e)))
            })?;
            Ok(())
        })();

        if resultado.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return resultado;
        }

        // 3) Si tocaba mover, borrar el original (ya hay copia verificada).
        if s.mode == Mode::Mover {
            let borrado = if s.use_recycle_bin {
                trash::delete(&entry.source).map_err(|e| format!("{}{}", e, PISTA_ADMIN))
            } else {
                std::fs::remove_file(&entry.source).map_err(|e| format!("{}{}", e, pista_para(&e)))
            };
            if let Err(e) = borrado {
                return Err(fallo(format!(
                    "el archivo YA esta en el destino, pero no se pudo borrar el original: {}",
                    e
                )));
            }
        }

        self.publish(&entry.name(), false);
        Ok(())
    }

    fn touch_status(&mut self, _i: usize, entry: &crate::plan::Entry) {
        self.publish(&entry.name(), false);
    }

    /// Deja en la ruta original un enlace (junction) a la carpeta nueva, para que la
    /// ruta antigua siga funcionando aunque los datos esten en el otro disco.
    fn crear_enlaces(&mut self, plan: &Plan) {
        if !self.s.link_back || self.s.mode != Mode::Mover || plan.links.is_empty() {
            return;
        }
        for l in &plan.links {
            if !l.posible() {
                self.log(
                    Level::Aviso,
                    format!("No se deja enlace en {}: {}.", l.source.display(), l.motivo),
                );
                continue;
            }
            self.enlaces_previstos += 1;
            // Si la carpeta original sigue teniendo algo dentro, no se enlaza: el enlace
            // esconderia esos archivos.
            if std::fs::symlink_metadata(&l.source).is_ok() {
                if crate::link::es_enlace(&l.source) {
                    self.log(
                        Level::Aviso,
                        format!("{} ya era un enlace; se deja como estaba.", l.source.display()),
                    );
                    continue;
                }
                if std::fs::remove_dir(&l.source).is_err() {
                    self.log(
                        Level::Aviso,
                        format!(
                            "No se deja enlace en {}: la carpeta original no quedo vacia \
                             (revisa los errores y los filtros que excluyen archivos).",
                            l.source.display()
                        ),
                    );
                    continue;
                }
            }
            match crate::link::crear_junction(&l.source, &l.target) {
                Ok(()) => {
                    self.enlaces_original += 1;
                    let leido = crate::link::destino_del_enlace(&l.source)
                        .unwrap_or_else(|| l.target.display().to_string());
                    self.log(
                        Level::Ok,
                        format!(
                            "Enlace creado y verificado: {} apunta a {} | la ruta original sigue \
                             funcionando, los datos estan ya en el otro disco.",
                            l.source.display(),
                            leido
                        ),
                    );
                }
                Err(e) => {
                    self.log(
                        Level::Error,
                        format!("No se pudo crear el enlace en {}: {}", l.source.display(), e),
                    );
                }
            }
        }
    }

    /// Recrea en el destino los enlaces que habia dentro del origen y los quita del
    /// origen. Si el enlace apuntaba a algo que tambien se ha movido, se reescribe
    /// para que siga apuntando al sitio correcto (asi un storage:link de Laravel
    /// sigue funcionando despues de cambiar de disco).
    fn recrear_enlaces_internos(&mut self, plan: &Plan) {
        if plan.enlaces_internos.is_empty() {
            return;
        }
        for e in &plan.enlaces_internos {
            let nuevo = remapear(&e.apunta_a, e.source.parent(), &plan.bases);
            if let Some(padre) = e.target.parent() {
                let _ = std::fs::create_dir_all(padre);
            }
            if std::fs::symlink_metadata(&e.target).is_ok() {
                self.log(
                    Level::Aviso,
                    format!(
                        "Ya habia algo en {}; no se toca y el enlace del origen se deja como estaba.",
                        e.target.display()
                    ),
                );
                continue;
            }
            let es_dir = e.es_junction || nuevo.is_dir();
            let res = if e.es_junction {
                crate::link::crear_junction(&e.target, &nuevo)
            } else {
                crate::link::crear_symlink(&e.target, &nuevo, es_dir)
            };
            match res {
                Ok(()) => {
                    self.enlaces_internos += 1;
                    self.log(
                        Level::Ok,
                        format!(
                            "Enlace que habia dentro del origen, recreado: {} -> {}",
                            e.target.display(),
                            nuevo.display()
                        ),
                    );
                    if self.s.mode == Mode::Mover {
                        let quitado = if es_dir {
                            std::fs::remove_dir(&e.source)
                        } else {
                            std::fs::remove_file(&e.source)
                        };
                        if quitado.is_err() {
                            self.log(
                                Level::Aviso,
                                format!("No se pudo quitar el enlace original {}", e.source.display()),
                            );
                        }
                    }
                }
                Err(err) => {
                    self.enlaces_fallidos += 1;
                    self.log(
                        Level::Aviso,
                        format!(
                            "No se pudo recrear el enlace {} -> {}: {}. Se deja el original donde estaba.",
                            e.target.display(),
                            nuevo.display(),
                            err
                        ),
                    );
                }
            }
        }
    }

    fn limpiar_carpetas_vacias(&mut self, plan: &Plan) {
        let mut borradas = 0u64;
        for d in &plan.dirs {
            if d.exists() && std::fs::remove_dir(d).is_ok() {
                borradas += 1;
            }
        }
        if borradas > 0 {
            self.log(
                Level::Info,
                format!("Se quitaron {} carpetas que quedaron vacias en el origen.", borradas),
            );
        }
    }

    fn finish(&mut self, cancelled: bool) {
        let elapsed = self.started.elapsed().as_secs_f64();
        let (ok, skipped, failed, done_bytes, total_bytes) = {
            let st = self.shared.st.lock().unwrap();
            (st.ok, st.skipped, st.failed, st.done_bytes, st.total_bytes)
        };
        let speed = if elapsed > 0.0 { done_bytes as f64 / elapsed } else { 0.0 };

        self.log(Level::Info, "-----------------------------------------------");
        self.log(
            Level::Info,
            format!(
                "Resumen: {} hechos, {} omitidos, {} con error | {} de {} en {} (media {})",
                ok,
                skipped,
                failed,
                crate::format::bytes(done_bytes),
                crate::format::bytes(total_bytes),
                crate::format::duration(elapsed),
                crate::format::speed(speed)
            ),
        );

        {
            let mut st = self.shared.st.lock().unwrap();
            st.elapsed = elapsed;
            st.speed = speed;
            st.eta = Some(0.0);
            st.enlaces_creados = self.enlaces_original + self.enlaces_internos;
            st.enlaces_previstos = self.enlaces_previstos;
            st.enlaces_fallidos = self.enlaces_fallidos;
            st.phase = if cancelled { Phase::Cancelado } else { Phase::Terminado };
            let mut extra = String::new();
            let total_enlaces = self.enlaces_original + self.enlaces_internos;
            if total_enlaces > 0 {
                extra.push_str(&format!(" Se crearon {} enlace(s).", total_enlaces));
            }
            if self.s.link_back && self.enlaces_previstos > 0 && self.enlaces_original == 0 {
                extra.push_str(
                    " AVISO: NO se pudo dejar el enlace en la ruta original; mira los avisos del registro.",
                );
            }
            if self.enlaces_fallidos > 0 {
                extra.push_str(&format!(
                    " No se pudieron recrear {} enlace(s): revisa el registro.",
                    self.enlaces_fallidos
                ));
            }
            st.message = if failed > 0 {
                format!("Terminado con {} archivo(s) con error. Revisa el registro.", failed)
            } else if cancelled {
                "Cancelado por el usuario.".to_string()
            } else if self.s.dry_run {
                format!("Simulacion terminada: {} archivos, {}.", ok, crate::format::bytes(done_bytes))
            } else {
                format!("Terminado: {} archivos, {}.{}", ok, crate::format::bytes(done_bytes), extra)
            };
        }
        let total_ok = failed == 0 && !cancelled;
        self.log(
            if total_ok {
                Level::Ok
            } else if cancelled {
                Level::Aviso
            } else {
                Level::Error
            },
            if failed == 0 && !cancelled {
                "Todo listo.".to_string()
            } else if cancelled {
                "Se detuvo la operacion. Lo que ya habia terminado sigue estando bien.".to_string()
            } else {
                "Termino con errores. Los archivos con error NO se borraron del origen.".to_string()
            },
        );
        if let Some(f) = self.log_file.as_mut() {
            let _ = f.flush();
        }
        self.shared.touch_now();
    }
}

/// Calcula el nuevo destino de un enlace despues de mover: si apuntaba a algo que
/// tambien se ha movido, se reescribe a su nueva ubicacion.
fn remapear(
    apunta_a: &Path,
    carpeta_del_enlace: Option<&Path>,
    bases: &[(PathBuf, PathBuf)],
) -> PathBuf {
    let absoluto = if apunta_a.is_absolute() {
        apunta_a.to_path_buf()
    } else if let Some(d) = carpeta_del_enlace {
        d.join(apunta_a)
    } else {
        apunta_a.to_path_buf()
    };
    for (src, dst) in bases {
        if let Ok(resto) = absoluto.strip_prefix(src) {
            return if resto.as_os_str().is_empty() {
                dst.clone()
            } else {
                dst.join(resto)
            };
        }
    }
    absoluto
}

fn tmp_path(target: &Path, seq: u64) -> PathBuf {
    let parent = target.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let name = target
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "archivo".to_string());
    parent.join(format!(
        ".rustmovee-parcial-{}-{}-{}",
        std::process::id(),
        seq,
        name
    ))
}

fn aplicar_fechas(src: &Path, dst: &Path) {
    let Ok(md) = std::fs::metadata(src) else { return };
    let mut times = FileTimes::new();
    if let Ok(m) = md.modified() {
        times = times.set_modified(m);
    }
    if let Ok(a) = md.accessed() {
        times = times.set_accessed(a);
    }
    if let Ok(f) = OpenOptions::new().write(true).open(dst) {
        let _ = f.set_times(times);
    }
}

/// Copia `src` a `dst` por trozos, informando de cada trozo y atendiendo pausa/cancelacion.
/// Devuelve el SHA-256 del original cuando `con_hash` es true.
fn copy_stream(
    src: &Path,
    dst: &Path,
    buf_size: usize,
    limit_bps: f64,
    con_hash: bool,
    shared: &Arc<Shared>,
    mut on_chunk: impl FnMut(u64) -> Result<(), CopyError>,
) -> Result<[u8; 32], CopyError> {
    let mut input = File::open(src).map_err(|e| fallo(format!("no se pudo abrir el original: {}", e)))?;
    let mut output = File::create(dst)
        .map_err(|e| fallo(format!("no se pudo crear la copia: {}{}", e, pista_para(&e))))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; buf_size.max(4096)];
    let t0 = Instant::now();
    let mut escritos: u64 = 0;

    loop {
        if shared.is_cancelled() {
            return Err(CopyError::Cancelado);
        }
        while shared.pause.load(Ordering::SeqCst) {
            if shared.is_cancelled() {
                return Err(CopyError::Cancelado);
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(fallo(format!("error de lectura: {}", e))),
        };
        output
            .write_all(&buf[..n])
            .map_err(|e| fallo(format!("error de escritura (disco lleno?): {}", e)))?;
        if con_hash {
            hasher.update(&buf[..n]);
        }
        escritos += n as u64;
        on_chunk(n as u64)?;

        if limit_bps > 0.0 {
            let esperado = escritos as f64 / limit_bps;
            let real = t0.elapsed().as_secs_f64();
            if esperado > real {
                std::thread::sleep(Duration::from_secs_f64(esperado - real));
            }
        }
    }

    output
        .flush()
        .map_err(|e| fallo(format!("no se pudo vaciar el buffer: {}", e)))?;
    drop(output);

    let h: [u8; 32] = hasher.finalize().into();
    Ok(h)
}

/// SHA-256 de un archivo, en trozos y atendiendo a Cancelar.
fn hash_file(path: &Path, shared: &Arc<Shared>) -> Result<[u8; 32], CopyError> {
    let mut f = File::open(path).map_err(|e| fallo(format!("no se pudo abrir para verificar: {}", e)))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if shared.is_cancelled() {
            return Err(CopyError::Cancelado);
        }
        let n = match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(fallo(format!("error al verificar: {}", e))),
        };
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// Media de velocidad suavizada.
struct SpeedMeter {
    last: Instant,
    last_bytes: u64,
    ema: f64,
}

impl SpeedMeter {
    fn new() -> Self {
        Self {
            last: Instant::now(),
            last_bytes: 0,
            ema: 0.0,
        }
    }

    fn update(&mut self, total: u64, _elapsed: f64) -> f64 {
        let dt = self.last.elapsed().as_secs_f64();
        if dt >= 0.3 {
            let db = total.saturating_sub(self.last_bytes) as f64;
            let inst = db / dt;
            self.ema = if self.ema <= 0.0 {
                inst
            } else {
                self.ema * 0.6 + inst * 0.4
            };
            self.last = Instant::now();
            self.last_bytes = total;
        }
        self.ema
    }
}
