//! Interfaz grafica de Rust-Movee (egui/eframe), en espanol y pensada para
//! que no haga falta saber nada de comandos.

use crate::config::{Conflict, Mode, Preset, Settings, Verify};
use crate::disk;
use crate::engine::{self, Level, Phase, Shared};
use crate::format as f;
use crate::plan::{self, Decision, EntryStatus, Plan};
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::Instant;

/// Fecha legible de un archivo ("2026-12-02 18:30"), o "-" si no se sabe.
fn fecha(t: Option<std::time::SystemTime>) -> String {
    match t {
        Some(t) => chrono::DateTime::<chrono::Local>::from(t)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
        None => "-".to_string(),
    }
}

/// Que esta haciendo ahora mismo el hilo de trabajo.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trabajo {
    Ninguno,
    Mover,
    Deshacer,
}

/// Lo necesario para poder volver atras despues de un movimiento.
struct UltimaOperacion {
    /// El plan que se ejecuto.
    plan: Plan,
    /// Como acabo cada archivo.
    statuses: Vec<EntryStatus>,
    /// Carpetas de origen que se quitaron de la lista (para devolverlas si se vuelve atras).
    quitadas: Vec<PathBuf>,
    /// Carpetas del destino que se crearon en esta operacion.
    carpetas_nuevas: Vec<PathBuf>,
    /// Avisos y errores de la operacion, para ensenarlos antes de volver atras.
    avisos: Vec<String>,
}

/// Datos de la vuelta atras que esta en marcha.
struct VueltaInfo {
    quitadas: Vec<PathBuf>,
    carpetas_nuevas: Vec<PathBuf>,
}

pub struct App {
    settings: Settings,
    sources: Vec<PathBuf>,
    dest: String,

    plan: Option<Plan>,
    plan_fp: String,
    dirty_since: Option<Instant>,
    last_check: Instant,
    scanning: bool,
    scan_rx: Option<Receiver<Result<Plan, String>>>,

    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,

    drives: Vec<disk::Drive>,
    drives_checked: Instant,

    show_help: bool,
    filter: String,
    only_errors: bool,
    log_autoscroll: bool,
    status: String,
    apply_all: Conflict,
    settings_dirty: bool,
    last_save: Instant,
    /// La aplicacion se esta ejecutando con permisos de administrador.
    es_admin: bool,
    /// Hay que preguntar por los permisos al arrancar.
    pedir_admin: bool,
    /// Ultimo movimiento, para poder deshacerlo.
    ultima: Option<UltimaOperacion>,
    /// Que esta haciendo el hilo de trabajo.
    trabajo: Trabajo,
    /// Se esta preguntando si volver atras.
    confirmar_deshacer: bool,
    /// Datos de la vuelta atras en marcha.
    vuelta: Option<VueltaInfo>,
    /// Mensaje que hay que ensenar en una ventana (para que un fallo no se pierda).
    aviso_volver: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = Settings::load();
        cc.egui_ctx.set_visuals(if settings.dark_theme {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        });
        let es_admin = crate::elevate::es_administrador();
        let pedir_admin = !es_admin && !settings.no_preguntar_admin;
        let shared = Shared::new();
        shared.attach(cc.egui_ctx.clone());
        shared.log(Level::Info, "Rust-Movee listo. Elige origen y destino para empezar.");
        if es_admin {
            shared.log(Level::Ok, "Ejecutando con permisos de administrador.");
        } else {
            shared.log(
                Level::Aviso,
                "Sin permisos de administrador: mover desde carpetas protegidas puede fallar al borrar el original.",
            );
        }

        let mut app = Self {
            settings,
            sources: Vec::new(),
            dest: String::new(),
            plan: None,
            plan_fp: String::new(),
            dirty_since: None,
            last_check: Instant::now(),
            scanning: false,
            scan_rx: None,
            shared,
            worker: None,
            drives: disk::list_drives(),
            drives_checked: Instant::now(),
            show_help: false,
            filter: String::new(),
            only_errors: false,
            log_autoscroll: true,
            status: "Anade carpetas de origen y elige un destino.".to_string(),
            apply_all: Conflict::Sobrescribir,
            settings_dirty: false,
            last_save: Instant::now(),
            es_admin,
            pedir_admin,
            ultima: None,
            trabajo: Trabajo::Ninguno,
            confirmar_deshacer: false,
            vuelta: None,
            aviso_volver: None,
        };
        // Si origen y destino estan en discos distintos, avisamos desde el principio.
        app.auto_analyze_if_due(true);
        app
    }

    // -----------------------------------------------------------------
    // Logica
    // -----------------------------------------------------------------

    fn running(&self) -> bool {
        self.worker.is_some()
    }

    fn fingerprint(&self) -> String {
        let srcs: Vec<String> = self
            .sources
            .iter()
            .map(|p| disk::normalize(p))
            .collect();
        format!(
            "{}\u{1}{}\u{1}{}",
            self.settings.fingerprint(),
            srcs.join("\u{2}"),
            self.dest.trim().to_lowercase()
        )
    }

    fn is_dirty(&self) -> bool {
        match &self.plan {
            None => true,
            Some(p) => p.fingerprint != self.fingerprint(),
        }
    }

    /// Lanza el analisis en segundo plano.
    fn analyze(&mut self) {
        if self.scanning || self.running() {
            return;
        }
        let dest = self.dest.trim().to_string();
        if dest.is_empty() || self.sources.is_empty() {
            self.status = "Primero elige al menos un origen y la carpeta de destino.".to_string();
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let sources = self.sources.clone();
        let settings = self.settings.clone();
        let fp = self.fingerprint();
        let shared = Arc::clone(&self.shared);
        self.scanning = true;
        self.status = "Analizando...".to_string();
        std::thread::spawn(move || {
            shared.set_phase(Phase::Analizando);
            shared.log(Level::Info, "Analizando el origen (no se toca nada todavia)...");
            let res = plan::build(&sources, &std::path::PathBuf::from(&dest), &settings, fp);
            match &res {
                Ok(p) => {
                    shared.log(
                        Level::Ok,
                        format!(
                            "Analisis listo: {} archivos, {} por tratar, {} choques{}.",
                            f::num(p.total_files),
                            f::num(p.files_to_do()),
                            f::num(p.conflicts as u64),
                            if p.filtered_out > 0 {
                                format!(", {} descartados por los filtros", f::num(p.filtered_out))
                            } else {
                                String::new()
                            }
                        ),
                    );
                    for w in &p.warnings {
                        shared.log(Level::Aviso, w.clone());
                    }
                }
                Err(e) => shared.log(Level::Error, e.clone()),
            }
            shared.set_phase(Phase::Inactivo);
            let _ = tx.send(res);
        });
        self.scan_rx = Some(rx);
    }

    fn auto_analyze_if_due(&mut self, force_check: bool) {
        if !self.settings.auto_analyze || self.scanning || self.running() {
            return;
        }
        if !force_check && self.last_check.elapsed() < std::time::Duration::from_millis(500) {
            return;
        }
        self.last_check = Instant::now();
        if self.dest.trim().is_empty() || self.sources.is_empty() {
            return;
        }
        if self.is_dirty() {
            let since = *self.dirty_since.get_or_insert_with(Instant::now);
            if since.elapsed() > std::time::Duration::from_millis(700) {
                self.dirty_since = None;
                self.analyze();
            }
        } else {
            self.dirty_since = None;
        }
    }

    fn start(&mut self) {
        let Some(plan) = self.plan.clone() else {
            self.status = "Pulsa Analizar antes de empezar.".to_string();
            return;
        };
        if plan.fingerprint != self.fingerprint() {
            self.status = "Los ajustes cambiaron desde el ultimo analisis: vuelve a analizar.".to_string();
            return;
        }
        if plan.pending > 0 {
            self.status = format!(
                "Hay {} archivos que ya existen en el destino. Decide que hacer con ellos (o usa los botones de arriba).",
                plan.pending
            );
            return;
        }
        if plan.insufficient_space && !self.settings.dry_run {
            self.status = "No hay espacio suficiente en el destino. Libera espacio o cambia el destino.".to_string();
            return;
        }
        let enlaces_pendientes = plan.links.iter().filter(|l| l.posible()).count();
        if plan.entries.is_empty() && enlaces_pendientes == 0 {
            self.status = "No hay nada que hacer con esta seleccion.".to_string();
            return;
        }
        if plan.entries.is_empty() {
            self.status = format!(
                "No hay archivos que mover: se creara el enlace de {} en la ruta original.",
                plan.sources
                    .first()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default()
            );
        }
        self.trabajo = Trabajo::Mover;
        // Un movimiento nuevo invalida la vuelta atras del anterior.
        self.ultima = None;
        self.vuelta = None;
        self.aviso_volver = None;
        let statuses: Vec<EntryStatus> = plan.entries.iter().map(|e| e.status.clone()).collect();
        self.shared.reset(plan.files_to_do(), plan.bytes_to_do(), statuses);
        self.shared.set_phase(Phase::Ejecutando);
        let settings = self.settings.clone();
        let shared = Arc::clone(&self.shared);
        self.worker = Some(engine::spawn(plan, settings, shared));
        self.status = "Trabajando...".to_string();
    }

    fn poll_scan(&mut self) {
        let Some(rx) = &self.scan_rx else { return };
        match rx.try_recv() {
            Ok(res) => {
                self.scan_rx = None;
                self.scanning = false;
                match res {
                    Ok(p) => {
                        self.status = format!(
                            "Analisis listo: {} archivos ({} por tratar).",
                            f::num(p.total_files),
                            f::num(p.files_to_do())
                        );
                        self.plan_fp = p.fingerprint.clone();
                        self.plan = Some(p);
                    }
                    Err(e) => {
                        self.status = e.clone();
                        self.plan = None;
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.scan_rx = None;
                self.scanning = false;
            }
        }
    }

    fn poll_worker(&mut self) {
        let finished = self.worker.as_ref().map(|h| h.is_finished()).unwrap_or(false);
        if finished {
            if let Some(h) = self.worker.take() {
                let _ = h.join();
            }
            self.tras_terminar();
        }
    }

    // -----------------------------------------------------------------
    // Interfaz
    // -----------------------------------------------------------------

    fn ui_top(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("barra_superior").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("Rust-Movee");
                ui.label(
                    egui::RichText::new("mover archivos entre discos, sin comandos")
                        .small()
                        .weak(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Ayuda / Como funciona").clicked() {
                        self.show_help = true;
                    }
                    let (txt, tip) = if self.settings.dark_theme {
                        ("Tema claro", "Cambiar a colores claros")
                    } else {
                        ("Tema oscuro", "Cambiar a colores oscuros")
                    };
                    if ui.button(txt).on_hover_text(tip).clicked() {
                        self.settings.dark_theme = !self.settings.dark_theme;
                        ui.ctx().set_visuals(if self.settings.dark_theme {
                            egui::Visuals::dark()
                        } else {
                            egui::Visuals::light()
                        });
                        self.settings_dirty = true;
                    }
                });
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Ajustes rapidos:");
                for p in Preset::ALL {
                    if ui
                        .button(p.label())
                        .on_hover_text(p.desc())
                        .clicked()
                    {
                        p.apply(&mut self.settings);
                        self.settings_dirty = true;
                        self.status = format!("Aplicado el ajuste rapido: {}", p.label());
                    }
                }
                ui.separator();
                ui.label(
                    egui::RichText::new("(pasa el raton por encima para ver que hace cada uno)")
                        .small()
                        .weak(),
                );
            });
            if !self.es_admin {
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(255, 190, 120),
                        egui::RichText::new("Sin permisos de administrador:").strong(),
                    );
                    ui.label(
                        egui::RichText::new(
                            "mover desde carpetas protegidas (Program Files, xampp, carpetas de otro usuario) puede fallar al borrar el original.",
                        )
                        .small(),
                    );
                    if ui
                        .button("Reiniciar como administrador")
                        .on_hover_text(
                            "Windows pedira permiso y la aplicacion se abrira de nuevo con permisos completos.",
                        )
                        .clicked()
                    {
                        self.pedir_permisos();
                    }
                });
            }
            ui.add_space(4.0);
        });
    }

    fn ui_bottom(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("barra_inferior").show(ui, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let st = self.shared.snapshot();
                let color = match st.phase {
                    Phase::Terminado => egui::Color32::from_rgb(120, 220, 120),
                    Phase::Cancelado => egui::Color32::from_rgb(240, 200, 100),
                    Phase::Ejecutando | Phase::Pausado | Phase::Analizando => {
                        egui::Color32::from_rgb(140, 190, 255)
                    }
                    Phase::Inactivo => egui::Color32::GRAY,
                };
                ui.colored_label(color, format!("[{}]", st.phase.label()));
                ui.label(&self.status);
            });
            ui.add_space(2.0);
        });
    }

    fn ui_side(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("panel_config")
            .resizable(true)
            .default_size(430.0)
            .min_size(340.0)
            .show(ui, |ui| {
                // La botonera queda SIEMPRE visible en la parte de abajo: solo se
                // desplazan los ajustes de arriba.
                egui::Panel::bottom("panel_acciones")
                    .resizable(false)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        ui.add_space(4.0);
                        self.botones(ui);
                        ui.add_space(8.0);
                    });

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.seccion_origen(ui);
                        ui.add_space(6.0);
                        self.seccion_destino(ui);
                        ui.add_space(6.0);
                        self.seccion_modo(ui);
                        ui.add_space(6.0);
                        self.seccion_avanzado(ui);
                        ui.add_space(10.0);
                    });
            });
    }

    fn seccion_origen(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("1. Que quieres mover (origen)")
            .default_open(true)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(
                        "Anade las carpetas o archivos de partida. Puedes anadir varias a la vez \
                         y tambien arrastrarlas desde el Explorador de Windows hasta esta ventana.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    if ui
                        .button("Anadir carpeta...")
                        .on_hover_text("Abre el explorador de carpetas de Windows")
                        .clicked()
                    {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_title("Elige la carpeta de ORIGEN")
                            .pick_folder()
                        {
                            if !self.sources.iter().any(|p| disk::normalize(p) == disk::normalize(&dir)) {
                                self.sources.push(dir);
                            }
                            self.settings_dirty = true;
                        }
                    }
                    if ui
                        .button("Anadir archivos...")
                        .on_hover_text("Elige uno o varios archivos sueltos")
                        .clicked()
                    {
                        if let Some(files) = rfd::FileDialog::new()
                            .set_title("Elige los archivos de ORIGEN")
                            .pick_files()
                        {
                            for file in files {
                                if !self.sources.iter().any(|p| disk::normalize(p) == disk::normalize(&file)) {
                                    self.sources.push(file);
                                }
                            }
                            self.settings_dirty = true;
                        }
                    }
                    if !self.sources.is_empty() && ui.button("Vaciar lista").clicked() {
                        self.sources.clear();
                        self.plan = None;
                        self.settings_dirty = true;
                    }
                });
                ui.add_space(4.0);

                if self.sources.is_empty() {
                    ui.colored_label(
                        egui::Color32::from_rgb(240, 200, 100),
                        "Todavia no has elegido ningun origen.",
                    );
                } else {
                    let mut quitar: Option<usize> = None;
                    for (i, src) in self.sources.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.small_button("x").on_hover_text("Quitar de la lista").clicked() {
                                quitar = Some(i);
                            }
                            let es_dir = src.is_dir();
                            let icono = if es_dir { "[carpeta]" } else { "[archivo]" };
                            let vol = disk::volume_root(src)
                                .map(|v| v.to_string_lossy().to_string())
                                .unwrap_or_default();
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} {}  {}",
                                    icono,
                                    f::ellipsize(&src.to_string_lossy(), 54),
                                    vol
                                ))
                                .small(),
                            )
                            .on_hover_text(src.to_string_lossy().to_string());
                        });
                    }
                    if let Some(i) = quitar {
                        self.sources.remove(i);
                        self.settings_dirty = true;
                    }
                }

                ui.add_space(4.0);
                if ui
                    .checkbox(&mut self.settings.include_root_folder, "Crear la carpeta de origen dentro del destino")
                    .on_hover_text(
                        "Desactivado (recomendado): se copia el CONTENIDO de la carpeta. \
                         Activado: se crea una carpeta con el nombre del origen y dentro va el contenido.",
                    )
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if ui
                    .checkbox(&mut self.settings.recurse, "Entrar en las subcarpetas")
                    .on_hover_text("Si lo desactivas, solo se tendran en cuenta los archivos que estan justo dentro del origen.")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if self.settings.recurse {
                    ui.horizontal(|ui| {
                        ui.label("Profundidad maxima:");
                        let mut d = self.settings.max_depth;
                        if ui
                            .add(egui::DragValue::new(&mut d).range(0..=50).speed(1))
                            .on_hover_text("0 = sin limite (todas las subcarpetas)")
                            .changed()
                        {
                            self.settings.max_depth = d;
                            self.settings_dirty = true;
                        }
                        ui.label(egui::RichText::new("0 = sin limite").small().weak());
                    });
                }
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Discos disponibles en este equipo:").small().strong());
                for d in &self.drives {
                    let etiqueta = if d.label.is_empty() {
                        "Disco local".to_string()
                    } else {
                        d.label.clone()
                    };
                    let tipo = if d.removable {
                        "extraible".to_string()
                    } else {
                        d.kind.clone()
                    };
                    let detalle = if d.fs.is_empty() {
                        tipo
                    } else {
                        format!("{}, {}", tipo, d.fs)
                    };
                    let texto = format!(
                        "{}  {}  {} libres de {}  ({})",
                        d.letter(),
                        etiqueta,
                        f::bytes(d.free),
                        f::bytes(d.total),
                        detalle
                    );
                    ui.label(egui::RichText::new(texto).small().weak());
                }
                if ui.small_button("Actualizar lista de discos").clicked() {
                    self.drives = disk::list_drives();
                    self.drives_checked = Instant::now();
                }
            });
    }

    fn seccion_destino(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("2. A donde van (destino)")
            .default_open(true)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(
                        "Puede ser una carpeta de otro disco, un pendrive o una carpeta de red.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    if ui
                        .button("Elegir carpeta destino...")
                        .on_hover_text("Abre el explorador de carpetas de Windows")
                        .clicked()
                    {
                        let mut dlg = rfd::FileDialog::new().set_title("Elige la carpeta de DESTINO");
                        if let Some(dir) = PathBuf::from(self.dest.trim()).parent() {
                            if dir.exists() {
                                dlg = dlg.set_directory(dir);
                            }
                        }
                        if let Some(dir) = dlg.pick_folder() {
                            self.dest = dir.to_string_lossy().to_string();
                            self.settings_dirty = true;
                        }
                    }
                    if ui.button("Limpiar").clicked() {
                        self.dest.clear();
                        self.settings_dirty = true;
                    }
                });
                ui.add_space(3.0);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.dest)
                            .desired_width(f32::INFINITY)
                            .hint_text("D:\\copia de seguridad"),
                    )
                    .changed()
                {
                    self.settings_dirty = true;
                }

                if !self.dest.trim().is_empty() && !self.sources.is_empty() {
                    let dest = PathBuf::from(self.dest.trim());
                    let mut mensajes: Vec<(egui::Color32, String)> = Vec::new();
                    if !dest.exists() {
                        mensajes.push((
                            egui::Color32::from_rgb(140, 190, 255),
                            "La carpeta de destino no existe todavia: se creara al empezar.".to_string(),
                        ));
                    }
                    match disk::free_space(&dest) {
                        Some(libre) => mensajes.push((
                            egui::Color32::GRAY,
                            format!("Espacio libre en el destino: {}.", f::bytes(libre)),
                        )),
                        None => {}
                    }
                    let mismo = self
                        .sources
                        .iter()
                        .all(|s| disk::same_volume(s, &dest));
                    if mismo {
                        mensajes.push((
                            egui::Color32::from_rgb(120, 220, 120),
                            if self.settings.mode == Mode::Mover {
                                "Mismo disco: mover aqui es instantaneo (solo se reubican los archivos).".to_string()
                            } else {
                                "Mismo disco: se copiara normal (el original se conserva).".to_string()
                            },
                        ));
                    } else {
                        mensajes.push((
                            egui::Color32::from_rgb(255, 190, 120),
                            if self.settings.mode == Mode::Mover {
                                "Discos distintos: cada archivo se copia, se verifica y despues se borra el original.".to_string()
                            } else {
                                "Discos distintos: se copiara byte a byte hasta el destino.".to_string()
                            },
                        ));
                    }
                    for (c, m) in mensajes {
                        ui.colored_label(c, egui::RichText::new(m).small());
                    }
                }

                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.label("Meter todo dentro de:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.dest_subfolder)
                                .desired_width(180.0)
                                .hint_text("(vacio = directo al destino)"),
                        )
                        .on_hover_text("Se creara esta subcarpeta dentro del destino y ahi ira todo.")
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                });
            });
    }

    fn seccion_modo(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("3. Que hacer: mover o copiar")
            .default_open(true)
            .show(ui, |ui| {
                for m in Mode::ALL {
                    if ui
                        .radio_value(&mut self.settings.mode, m, m.label())
                        .on_hover_text(m.desc())
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                }
                ui.label(egui::RichText::new(self.settings.mode.desc()).small().weak());
                ui.add_space(4.0);
                let en_mover = self.settings.mode == Mode::Mover;
                if ui
                    .add_enabled(
                        en_mover,
                        egui::Checkbox::new(
                            &mut self.settings.link_back,
                            "Dejar la ruta original funcionando (enlace al disco nuevo)",
                        ),
                    )
                    .on_hover_text(
                        "Windows creara en la ubicacion original un enlace de directorio (junction) que \
                         apunta a la carpeta nueva del otro disco.\n\n\
                         Todo lo que busque la ruta antigua (accesos directos, programas, juegos, \
                         tareas programadas) seguira funcionando igual, pero los archivos ya no \
                         ocupan espacio en el disco original.\n\n\
                         Necesita que el disco de la ruta original sea NTFS y que el destino sea una \
                         carpeta local (no de red). No se puede deshacer automaticamente: para volver \
                         atras, borra el enlace y mueve los datos de nuevo.",
                    )
                    .changed()
                {
                    self.settings_dirty = true;
                }
                ui.label(
                    egui::RichText::new(if en_mover {
                        "La carpeta original se reemplaza por un enlace: se abre igual que siempre, pero \
                         los datos viven en el destino. Cada carpeta de origen se guardara en su propia \
                         subcarpeta dentro del destino para poder enlazarla."
                    } else {
                        "Solo tiene sentido al MOVER: si copias, el original se queda donde esta."
                    })
                    .small()
                    .weak(),
                );
                ui.add_space(6.0);

                ui.label(egui::RichText::new("Verificacion de la copia").strong());
                ui.label(
                    egui::RichText::new(
                        "Comprobar que lo que llego al destino es identico a lo que salio del origen. \
                         Con discos distintos, verificar es lo que evita perder datos al borrar el original.",
                    )
                    .small()
                    .weak(),
                );
                for v in Verify::ALL {
                    if ui
                        .radio_value(&mut self.settings.verify, v, v.label())
                        .on_hover_text(v.desc())
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                }
                ui.label(egui::RichText::new(self.settings.verify.desc()).small().weak());

                if self.settings.mode == Mode::Mover && self.settings.verify == Verify::Ninguna {
                    ui.colored_label(
                        egui::Color32::from_rgb(240, 140, 140),
                        egui::RichText::new(
                            "Atencion: mover sin verificar borra el original sin comprobar la copia.",
                        )
                        .small(),
                    );
                }
            });
    }

    fn seccion_avanzado(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("4. Ajustes avanzados (opcional)")
            .default_open(false)
            .show(ui, |ui| {
                // --- Conflictos ---
                ui.label(egui::RichText::new("Si el archivo ya existe en el destino").strong());
                for c in Conflict::ALL {
                    if ui
                        .radio_value(&mut self.settings.conflict, c, c.label())
                        .on_hover_text(c.desc())
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                }
                ui.label(egui::RichText::new(self.settings.conflict.desc()).small().weak());
                ui.separator();

                // --- Filtros ---
                ui.label(egui::RichText::new("Que archivos entran (filtros)").strong());
                ui.horizontal(|ui| {
                    ui.label("Solo extensiones:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.include_exts)
                                .desired_width(180.0)
                                .hint_text("jpg,png,mp4"),
                        )
                        .on_hover_text("Separadas por comas. Vacio = todas las extensiones.")
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Excluir extensiones:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.exclude_exts)
                                .desired_width(180.0)
                                .hint_text("tmp,part"),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Excluir nombres:");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.settings.exclude_names)
                                .desired_width(180.0)
                                .hint_text("*.tmp,desktop.ini,cache*"),
                        )
                        .on_hover_text("Comodines: * = cualquier cosa, ? = un caracter.")
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Tamano minimo (MB):");
                    if ui
                        .add(egui::DragValue::new(&mut self.settings.min_size_mb).range(0.0..=1_000_000.0).speed(0.5))
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.label("maximo:");
                    if ui
                        .add(egui::DragValue::new(&mut self.settings.max_size_mb).range(0.0..=1_000_000.0).speed(0.5))
                        .on_hover_text("0 = sin limite")
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                });
                if ui
                    .checkbox(&mut self.settings.skip_hidden, "Saltar archivos y carpetas ocultos")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if ui
                    .checkbox(&mut self.settings.skip_system, "Saltar archivos de sistema")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                ui.separator();

                // --- Estructura y borrado ---
                ui.label(egui::RichText::new("Estructura y borrado").strong());
                if ui
                    .checkbox(&mut self.settings.flatten, "Aplanar (no recrear las subcarpetas)")
                    .on_hover_text("Todos los archivos van a la misma carpeta del destino.")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if ui
                    .checkbox(&mut self.settings.preserve_timestamps, "Conservar fecha y hora originales")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if ui
                    .checkbox(&mut self.settings.delete_empty_dirs, "Al mover: quitar del origen las carpetas que queden vacias")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if ui
                    .checkbox(&mut self.settings.use_recycle_bin, "Borrar el original a la Papelera de reciclaje")
                    .on_hover_text(
                        "Mas seguro: si te arrepientes, puedes recuperarlo desde la Papelera. \
                         Es algo mas lento y tambien desactiva el movimiento instantaneo dentro del mismo disco.",
                    )
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if ui
                    .checkbox(&mut self.settings.force_copy, "Forzar copiar+borrar aunque sea el mismo disco")
                    .on_hover_text("Util para probar el camino lento, o si el movimiento instantaneo te da problemas.")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                ui.separator();

                // --- Rendimiento ---
                ui.label(egui::RichText::new("Rendimiento y errores").strong());
                ui.horizontal(|ui| {
                    ui.label("Trozo de lectura:");
                    let mut kb = self.settings.buffer_kb;
                    if ui
                        .add(egui::DragValue::new(&mut kb).range(4..=65536).speed(16).suffix(" KB"))
                        .on_hover_text("Bloque de lectura/escritura. 4 MB va bien en casi todo.")
                        .changed()
                    {
                        self.settings.buffer_kb = kb;
                        self.settings_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Limite de velocidad:");
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.settings.speed_limit_mbps)
                                .range(0.0..=10_000.0)
                                .speed(1.0)
                                .suffix(" MB/s"),
                        )
                        .on_hover_text("0 = sin limite. Util para no saturar un USB o la red.")
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Reintentos por archivo:");
                    let mut r = self.settings.retries;
                    if ui.add(egui::DragValue::new(&mut r).range(0..=10)).changed() {
                        self.settings.retries = r;
                        self.settings_dirty = true;
                    }
                    ui.label("espera:");
                    let mut d = self.settings.retry_delay_ms;
                    if ui
                        .add(egui::DragValue::new(&mut d).range(0..=60_000).speed(50).suffix(" ms"))
                        .changed()
                    {
                        self.settings.retry_delay_ms = d;
                        self.settings_dirty = true;
                    }
                });
                ui.separator();

                // --- Seguridad y registro ---
                ui.label(egui::RichText::new("Seguridad y registro").strong());
                if ui
                    .checkbox(&mut self.settings.dry_run, "SIMULACION: solo decirme que haria, sin tocar nada")
                    .on_hover_text("Perfecto para comprobar antes de lanzar el movimiento de verdad.")
                    .changed()
                {
                    self.settings_dirty = true;
                    if self.settings.dry_run {
                        self.status = "Simulacion activada: no se modificara ningun archivo.".to_string();
                    }
                }
                if ui
                    .checkbox(&mut self.settings.write_log, "Guardar un registro en un archivo")
                    .changed()
                {
                    self.settings_dirty = true;
                }
                if self.settings.write_log {
                    ui.horizontal(|ui| {
                        if ui.button("Elegir archivo de registro...").clicked() {
                            if let Some(p) = rfd::FileDialog::new()
                                .set_title("Donde guardar el registro")
                                .set_file_name("rust-movee.log")
                                .save_file()
                            {
                                self.settings.log_path = p.to_string_lossy().to_string();
                                self.settings_dirty = true;
                            }
                        }
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.settings.log_path)
                                    .desired_width(240.0),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                    });
                }
                if ui
                    .checkbox(&mut self.settings.auto_analyze, "Analizar automaticamente al cambiar algo")
                    .changed()
                {
                    self.settings_dirty = true;
                }
            });
    }

    fn botones(&mut self, ui: &mut egui::Ui) {
        let ocupado = self.scanning || self.running();
        let st = self.shared.snapshot();
        let en_pausa = self.shared.pause.load(std::sync::atomic::Ordering::SeqCst);

        // horizontal_wrapped: si la ventana es estrecha, la botonera baja de linea en
        // vez de salirse del panel (ahora esta fija abajo y no hay scroll).
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!ocupado, egui::Button::new("Analizar"))
                .on_hover_text("Mira que se va a hacer antes de tocar nada. No modifica archivos.")
                .clicked()
            {
                self.analyze();
            }
            let puede_iniciar = !ocupado && self.plan.is_some() && self.plan.as_ref().map(|p| p.pending == 0).unwrap_or(false);
            let texto = if self.settings.dry_run { "Simular" } else { "INICIAR" };
            if ui
                .add_enabled(puede_iniciar, egui::Button::new(egui::RichText::new(texto).strong()))
                .on_hover_text("Empieza la operacion con los ajustes actuales.")
                .clicked()
            {
                self.start();
            }
            if self.running() {
                let etiqueta = if en_pausa { "Reanudar" } else { "Pausar" };
                if ui.button(etiqueta).clicked() {
                    self.shared.set_pause(!en_pausa);
                }
                if ui
                    .button(egui::RichText::new("Cancelar").color(egui::Color32::from_rgb(255, 160, 160)))
                    .clicked()
                {
                    self.shared.request_cancel();
                    self.status = "Cancelando...".to_string();
                }
            }
            if self.ultima.is_some() && !ocupado {
                if ui
                    .button(
                        egui::RichText::new("Volver atras")
                            .color(egui::Color32::from_rgb(255, 200, 140)),
                    )
                    .on_hover_text(
                        "Deshace el ultimo movimiento: devuelve al origen lo que si se movio y quita del destino la carpeta que se creo.",
                    )
                    .clicked()
                {
                    self.confirmar_deshacer = true;
                }
            }
        });

        if st.phase == Phase::Terminado || st.phase == Phase::Cancelado {
            if !self.dest.trim().is_empty() && PathBuf::from(self.dest.trim()).exists() {
                if ui.button("Abrir la carpeta de destino").clicked() {
                    let _ = open::that(self.dest.trim());
                }
            }
        }
    }

    fn ui_center(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            let st = self.shared.snapshot();
            if self.running() || matches!(st.phase, Phase::Terminado | Phase::Cancelado) {
                self.panel_progreso(ui, &st);
                ui.separator();
            }
            if self.scanning {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    ui.label("Analizando las carpetas de origen...");
                });
                return;
            }
            match self.plan.clone() {
                None => {
                    self.pantalla_inicio(ui);
                    // Si ya se movio algo, la lista puede quedar vacia: el registro sigue
                    // siendo lo mas util que ensenar.
                    if !st.log.is_empty() {
                        ui.add_space(8.0);
                        ui.separator();
                        self.panel_registro(ui);
                    }
                }
                Some(p) => self.panel_plan(ui, &p),
            }
        });
    }

    fn pantalla_inicio(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.heading("Como se usa (3 pasos)");
        ui.add_space(6.0);
        for (n, t) in [
            (
                "1. Origen",
                "En el panel de la izquierda pulsa \"Anadir carpeta...\" y elige de donde salen los archivos. \
                 Puedes anadir varias carpetas y arrastrarlas aqui desde el Explorador.",
            ),
            (
                "2. Destino",
                "Pulsa \"Elegir carpeta destino...\" y elige el otro disco o la carpeta donde quieres que acaben.",
            ),
            (
                "3. Revisar y lanzar",
                "Pulsa \"Analizar\" para ver exactamente que se va a hacer (cuantos archivos, cuanto ocupan, \
                 que choques hay). Cuando todo te cuadre, pulsa INICIAR.",
            ),
        ] {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(t).strong());
            });
            ui.label(egui::RichText::new(format!("      {}", n)).small().weak());
            ui.add_space(8.0);
        }
        ui.separator();
        ui.label(egui::RichText::new("Consejos de seguridad").strong());
        for t in [
            "Nada se borra del origen hasta que la copia esta completa y verificada.",
            "La copia se escribe primero en un archivo temporal y solo despues se pone en su sitio: \
             cancelar nunca deja archivos a medias.",
            "Con \"SIMULACION\" activada puedes ver el plan completo sin tocar ni un byte. \
             Se activa en Ajustes avanzados.",
            "Si tienes dudas, usa el ajuste rapido \"Seguro\": mueve verificando SHA-256 y pregunta antes de pisar nada.",
        ] {
            ui.label(format!("  • {}", t));
        }
    }

    fn panel_progreso(&mut self, ui: &mut egui::Ui, st: &crate::engine::RunState) {
        let frac = if st.total_bytes > 0 {
            (st.done_bytes as f32 / st.total_bytes as f32).clamp(0.0, 1.0)
        } else {
            f::pct(st.done_files, st.total_files) / 100.0
        };
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Progreso").strong());
            ui.label(
                egui::RichText::new(format!(
                    "{} / {} archivos    {} de {}",
                    f::num(st.done_files),
                    f::num(st.total_files),
                    f::bytes(st.done_bytes),
                    f::bytes(st.total_bytes)
                ))
                .small(),
            );
        });
        ui.add(
            egui::ProgressBar::new(frac)
                .desired_width(f32::INFINITY)
                .text(format!("{}%", (frac * 100.0).round() as i32)),
        );
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("Velocidad: {}", f::speed(st.speed))).small());
            ui.separator();
            ui.label(egui::RichText::new(format!("Tiempo: {}", f::duration(st.elapsed))).small());
            ui.separator();
            match st.eta {
                Some(e) if st.phase.running() => {
                    ui.label(egui::RichText::new(format!("Falta: {}", f::duration(e))).small());
                }
                _ => {
                    ui.label(egui::RichText::new("Falta: —").small());
                }
            }
            ui.separator();
            ui.colored_label(
                egui::Color32::from_rgb(120, 220, 120),
                egui::RichText::new(format!("OK: {}", f::num(st.ok))).small(),
            );
            ui.colored_label(
                egui::Color32::from_rgb(240, 200, 100),
                egui::RichText::new(format!("Omitidos: {}", f::num(st.skipped))).small(),
            );
            ui.colored_label(
                egui::Color32::from_rgb(240, 120, 120),
                egui::RichText::new(format!("Errores: {}", f::num(st.failed))).small(),
            );
        });
        if !st.current.is_empty() {
            ui.label(
                egui::RichText::new(format!("Ahora: {}", f::ellipsize(&st.current, 110)))
                    .small()
                    .weak(),
            );
        }
    }

    fn panel_plan(&mut self, ui: &mut egui::Ui, p: &Plan) {
        let desactualizado = p.fingerprint != self.fingerprint();
        if desactualizado {
            ui.colored_label(
                egui::Color32::from_rgb(240, 200, 100),
                "Los ajustes cambiaron desde este analisis. Pulsa \"Analizar\" para actualizarlo.",
            );
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Resumen del analisis").strong());
            ui.separator();
            ui.label(format!("{} archivos encontrados", f::num(p.total_files)));
            ui.separator();
            ui.label(format!("{} origen(es)", f::num(p.sources.len() as u64)));
            ui.separator();
            ui.label(format!("{} por tratar ({})", f::num(p.files_to_do()), f::bytes(p.bytes_to_do())));
            ui.separator();
            if p.conflicts > 0 {
                ui.colored_label(
                    egui::Color32::from_rgb(240, 200, 100),
                    format!("{} ya existen en el destino", f::num(p.conflicts as u64)),
                );
            } else {
                ui.label("Sin choques de nombres");
            }
            if p.filtered_out > 0 {
                ui.separator();
                ui.label(egui::RichText::new(format!("{} descartados por filtros", f::num(p.filtered_out))).weak());
            }
        });

        if p.pending > 0 {
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.colored_label(
                    egui::Color32::from_rgb(240, 200, 100),
                    format!(
                        "Hay {} archivos que ya existen en el destino. Elige que hacer con ellos:",
                        f::num(p.pending as u64)
                    ),
                );
                ui.horizontal_wrapped(|ui| {
                    for c in [Conflict::Sobrescribir, Conflict::Omitir, Conflict::Renombrar] {
                        if ui
                            .button(format!("{} a todos", c.short()))
                            .on_hover_text(c.desc())
                            .clicked()
                        {
                            self.apply_all = c;
                            if let Some(pl) = self.plan.as_mut() {
                                pl.resolve_all(c);
                            }
                        }
                    }
                    ui.label(
                        egui::RichText::new("(o decidelo archivo por archivo en la tabla de abajo)")
                            .small()
                            .weak(),
                    );
                });
            });
        }

        for w in &p.warnings {
            ui.colored_label(
                egui::Color32::from_rgb(240, 200, 100),
                egui::RichText::new(format!("Aviso: {}", w)).small(),
            );
        }
        if p.insufficient_space {
            ui.colored_label(
                egui::Color32::from_rgb(240, 120, 120),
                egui::RichText::new("No hay espacio suficiente en el destino.").strong(),
            );
        }

        if !p.links.is_empty() {
            ui.add_space(4.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(
                    egui::RichText::new("La ruta original seguira funcionando (enlace)").strong(),
                );
                for l in &p.links {
                    if l.posible() {
                        ui.colored_label(
                            egui::Color32::from_rgb(140, 220, 255),
                            egui::RichText::new(format!(
                                "{}   ->   {}",
                                f::ellipsize(&l.source.to_string_lossy(), 44),
                                f::ellipsize(&l.target.to_string_lossy(), 44)
                            ))
                            .small(),
                        );
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(240, 200, 100),
                            egui::RichText::new(format!(
                                "sin enlace en {}: {}",
                                f::ellipsize(&l.source.to_string_lossy(), 38),
                                l.motivo
                            ))
                            .small(),
                        );
                    }
                }
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Buscar:");
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .desired_width(220.0)
                    .hint_text("parte del nombre"),
            );
            ui.checkbox(&mut self.only_errors, "Solo errores");
            ui.label(
                egui::RichText::new(format!("{} filas", f::num(p.total_files)))
                    .small()
                    .weak(),
            );
        });
        ui.add_space(2.0);
        self.tabla_archivos(ui, p);
        ui.add_space(4.0);
        ui.separator();
        self.panel_registro(ui);
    }

    fn tabla_archivos(&mut self, ui: &mut egui::Ui, p: &Plan) {
        let filtro = self.filter.trim().to_lowercase();
        let indices: Vec<usize> = p
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if self.only_errors && !matches!(e.status, EntryStatus::Error(_)) {
                    return false;
                }
                if filtro.is_empty() {
                    return true;
                }
                e.name().to_lowercase().contains(&filtro) || e.rel.to_lowercase().contains(&filtro)
            })
            .map(|(i, _)| i)
            .collect();

        let row_h = 22.0;
        let total = indices.len();
        let statuses = self.shared.status.read().unwrap().clone();
        let mut cambios: Vec<(usize, Decision)> = Vec::new();

        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Archivo").strong().small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new("Estado").strong().small());
                });
            });
            ui.separator();
            let max_h = (ui.available_height() - 10.0).clamp(120.0, 420.0);
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .auto_shrink([false, false])
                .show_rows(ui, row_h, total, |ui, range| {
                    for fila in range {
                        let idx = indices[fila];
                        let e = &p.entries[idx];
                        let estado = statuses.get(idx).cloned().unwrap_or(EntryStatus::Pendiente);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{}  {}",
                                    if e.conflict { "!" } else { " " },
                                    f::ellipsize(&e.name(), 44)
                                ))
                                .small(),
                            )
                            .on_hover_text(format!(
                                "Origen: {}\nDestino: {}\nModificado: {}",
                                e.source.display(),
                                e.target.display(),
                                fecha(e.modified)
                            ));
                            ui.label(egui::RichText::new(f::bytes(e.size)).small().weak());

                            // Decision (solo cuando hay choque y toca preguntar).
                            if e.pending {
                                ui.separator();
                                ui.label(egui::RichText::new("ya existe:").small().weak());
                                for d in [Decision::Sobrescribir, Decision::Omitir, Decision::Renombrar] {
                                    if ui
                                        .selectable_label(e.decision == d, egui::RichText::new(d.label()).small())
                                        .clicked()
                                    {
                                        cambios.push((idx, d));
                                    }
                                }
                            } else if e.conflict {
                                ui.label(
                                    egui::RichText::new(format!("[{}]", e.decision.label()))
                                        .small()
                                        .weak(),
                                );
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let color = match &estado {
                                    EntryStatus::Hecho => egui::Color32::from_rgb(120, 220, 120),
                                    EntryStatus::Error(_) => egui::Color32::from_rgb(240, 120, 120),
                                    EntryStatus::Omitido => egui::Color32::from_rgb(240, 200, 100),
                                    EntryStatus::Copiando => egui::Color32::from_rgb(140, 190, 255),
                                    EntryStatus::Simulado => egui::Color32::from_rgb(160, 200, 255),
                                    EntryStatus::Pendiente => egui::Color32::GRAY,
                                };
                                ui.colored_label(color, egui::RichText::new(f::ellipsize(&estado.label(), 60)).small())
                                    .on_hover_text(estado.label());
                            });
                        });
                    }
                });
        });

        if !cambios.is_empty() {
            if let Some(pl) = self.plan.as_mut() {
                for (i, d) in cambios {
                    if let Some(e) = pl.entries.get_mut(i) {
                        if d == Decision::Renombrar {
                            let taken = std::collections::HashSet::new();
                            e.target = plan::unique_target(&e.target, &taken);
                        }
                        e.decision = d;
                        e.pending = false;
                    }
                }
                pl.pending = pl.entries.iter().filter(|e| e.pending).count();
            }
        }
    }

    fn panel_registro(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Registro de lo que va pasando").strong());
            ui.checkbox(&mut self.log_autoscroll, "Seguir el final");
        });
        let st = self.shared.snapshot();
        let alto = (ui.available_height() - 10.0).clamp(100.0, 320.0);
        egui::ScrollArea::vertical()
            .max_height(alto)
            .auto_shrink([false, false])
            .stick_to_bottom(self.log_autoscroll)
            .show(ui, |ui| {
                if st.log.is_empty() {
                    ui.label(egui::RichText::new("(aqui aparecera el detalle)").weak().small());
                }
                for l in &st.log {
                    let color = match l.level {
                        Level::Info => egui::Color32::from_rgb(180, 190, 200),
                        Level::Ok => egui::Color32::from_rgb(120, 220, 120),
                        Level::Aviso => egui::Color32::from_rgb(240, 200, 100),
                        Level::Error => egui::Color32::from_rgb(240, 120, 120),
                    };
                    ui.colored_label(
                        color,
                        egui::RichText::new(format!("[{}] {}", l.t, l.msg)).monospace().small(),
                    );
                }
            });
    }

    fn ui_help(&mut self, ui: &mut egui::Ui) {
        if !self.show_help {
            return;
        }
        let mut abierto = self.show_help;
        egui::Window::new("Ayuda: como funciona Rust-Movee")
            .open(&mut abierto)
            .default_size([760.0, 560.0])
            .resizable(true)
            .show(ui.ctx(), |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (titulo, cuerpo) in AYUDA {
                        ui.heading(*titulo);
                        ui.add_space(2.0);
                        ui.label(*cuerpo);
                        ui.add_space(10.0);
                    }
                });
            });
        self.show_help = abierto && !ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
    }
}

impl App {
    /// Que hacer cuando el hilo de trabajo termina.
    fn tras_terminar(&mut self) {
        let st = self.shared.snapshot();
        let statuses = self.shared.status.read().unwrap().clone();

        // Pasar los estados al plan, para que la tabla los muestre.
        if let Some(p) = self.plan.as_mut() {
            for (i, e) in p.entries.iter_mut().enumerate() {
                if let Some(s) = statuses.get(i) {
                    e.status = s.clone();
                }
            }
        }

        match self.trabajo {
            Trabajo::Mover => self.terminar_movimiento(&st, statuses),
            Trabajo::Deshacer => self.terminar_vuelta(&st),
            Trabajo::Ninguno => self.status = st.message.clone(),
        }
        self.trabajo = Trabajo::Ninguno;
    }

    /// Un movimiento termino. Si salio todo bien, la carpeta movida se quita de la
    /// lista (como si se pulsara su x). Si hubo cualquier error o aviso se queda, y
    /// ademas se ofrece volver atras.
    fn terminar_movimiento(&mut self, st: &crate::engine::RunState, statuses: Vec<EntryStatus>) {
        let Some(plan) = self.plan.clone() else {
            self.status = st.message.clone();
            return;
        };

        let completas = plan::fuentes_completadas(&plan, &statuses);
        let enlaces_ok = !self.settings.link_back
            || (st.enlaces_fallidos == 0 && st.enlaces_creados >= st.enlaces_previstos);
        let limpio = st.phase == Phase::Terminado
            && st.failed == 0
            && st.skipped == 0
            && st.avisos == 0
            && !self.settings.dry_run
            && enlaces_ok;

        // Carpetas del destino que ha creado esta operacion.
        let mut carpetas_nuevas = Vec::new();
        for (i, (_, base)) in plan.bases.iter().enumerate() {
            if plan.bases_nuevas.get(i).copied().unwrap_or(false) {
                carpetas_nuevas.push(base.clone());
            }
        }
        if plan.destino_raiz_nuevo {
            carpetas_nuevas.push(plan.dest_root.clone());
        }

        let movidos = statuses.iter().filter(|s| **s == EntryStatus::Hecho).count() as u64;
        let mut quitadas = Vec::new();

        if limpio && !completas.is_empty() {
            // Se quitan de la lista las carpetas que se movieron enteras y bien.
            for r in completas.iter().rev() {
                if let Some((src, _)) = plan.bases.get(*r) {
                    if let Some(pos) = self.sources.iter().position(|p| p == src) {
                        self.sources.remove(pos);
                        quitadas.push(src.clone());
                    }
                }
            }
            self.plan = None;
            self.status = if quitadas.is_empty() {
                "Terminado: todo correcto.".to_string()
            } else {
                format!(
                    "Terminado y quitado de la lista: {}",
                    quitadas
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
        } else if limpio {
            self.status = "Terminado: todo correcto.".to_string();
        } else {
            self.status = format!(
                "{} La carpeta se queda en la lista por si quieres reintentar, y puedes volver atras.",
                st.message
            );
        }

        if self.settings.mode == Mode::Mover && movidos > 0 {
            let avisos: Vec<String> = st
                .log
                .iter()
                .filter(|l| l.level != crate::engine::Level::Info)
                .map(|l| format!("[{}] {}", l.t, l.msg))
                .collect();
            self.ultima = Some(UltimaOperacion {
                plan,
                statuses,
                quitadas,
                carpetas_nuevas,
                avisos,
            });
        } else {
            self.ultima = None;
        }
    }

    /// La vuelta atras termino: se quitan del destino las carpetas vacias que se
    /// crearon y se devuelven a la lista los origenes que se habian quitado.
    fn terminar_vuelta(&mut self, st: &crate::engine::RunState) {
        let Some(info) = self.vuelta.take() else {
            self.status = st.message.clone();
            return;
        };

        let mut quitadas = Vec::new();
        for c in &info.carpetas_nuevas {
            if std::fs::remove_dir(c).is_ok() {
                quitadas.push(c.display().to_string());
            }
        }

        let mut vueltos = 0;
        for s in &info.quitadas {
            if s.exists() && !self.sources.iter().any(|p| p == s) {
                self.sources.push(s.clone());
                vueltos += 1;
            }
        }

        self.plan = None;
        self.status = if st.failed > 0 {
            format!(
                "Vuelta atras terminada con {} error(es). {}",
                st.failed, st.message
            )
        } else {
            let mut m = format!(
                "Deshecho: {} archivo(s) devueltos a su sitio original.",
                crate::format::num(st.ok)
            );
            if !quitadas.is_empty() {
                m.push_str(&format!(" Quitadas del destino: {}.", quitadas.join(", ")));
            }
            if vueltos > 0 {
                m.push_str(&format!(" {} origen(es) devueltos a la lista.", vueltos));
            }
            m
        };
    }

    /// Lanza la vuelta atras del ultimo movimiento.
    fn hacer_deshacer(&mut self) {
        let Some(u) = self.ultima.take() else { return };

        // Solo tiene sentido si los archivos siguen en el destino.
        let hay_datos = u
            .plan
            .entries
            .iter()
            .zip(u.statuses.iter())
            .any(|(e, s)| {
                *s == EntryStatus::Hecho && std::fs::symlink_metadata(&e.target).is_ok()
            });
        if !hay_datos {
            let m = "No hay nada que devolver: los archivos ya no estan en el destino."
                .to_string();
            self.status = m.clone();
            self.aviso_volver = Some(m);
            self.ultima = Some(u);
            return;
        }

        // Si el movimiento dejo la ruta original como enlace, hay que quitarlo antes:
        // mientras exista, "en el origen ya hay algo" y no se puede devolver nada.
        let enlaces = plan::quitar_enlaces_de_la_ruta_original(&u.plan);
        if enlaces > 0 {
            self.shared.log(
                crate::engine::Level::Info,
                format!(
                    "Quitados {} enlace(s) de la ruta original para poder devolver los archivos.",
                    enlaces
                ),
            );
        }

        let (entradas, avisos) = plan::plan_de_vuelta(&u.plan, &u.statuses);
        if entradas.is_empty() {
            let m = if avisos.is_empty() {
                "No hay nada que devolver.".to_string()
            } else {
                format!("No se pudo volver atras:\\n\\n{}", avisos.join("\\n"))
            };
            self.status = m.replace('\n', " ");
            self.aviso_volver = Some(m);
            self.ultima = Some(u);
            return;
        }

        let bytes: u64 = entradas.iter().map(|e| e.size).sum();
        let mut p = Plan::default();
        p.dest_root = u.plan.dest_root.clone();
        p.sources = u.plan.sources.clone();
        p.bases = u.plan.bases.clone();
        p.bases_nuevas = u.plan.bases_nuevas.clone();
        p.destino_raiz_nuevo = u.plan.destino_raiz_nuevo;
        p.total_files = entradas.len() as u64;
        p.total_bytes = bytes;
        p.dirs = plan::carpetas_del_destino(&entradas, &u.plan);
        p.entries = entradas;

        let mut s = self.settings.clone();
        s.mode = Mode::Mover;
        s.link_back = false;
        s.delete_empty_dirs = true;
        s.dry_run = false;
        s.use_recycle_bin = false;
        s.force_copy = false;

        let statuses = vec![EntryStatus::Pendiente; p.entries.len()];
        self.shared.reset(p.total_files, p.total_bytes, statuses);
        self.shared.set_phase(Phase::Ejecutando);
        self.shared.log(
            crate::engine::Level::Info,
            format!(
                "=== VOLVER ATRAS | {} archivos | {} | devolviendo al origen ===",
                crate::format::num(p.total_files),
                crate::format::bytes(bytes)
            ),
        );
        for a in &avisos {
            self.shared.log(crate::engine::Level::Aviso, a.clone());
        }

        self.vuelta = Some(VueltaInfo {
            quitadas: u.quitadas,
            carpetas_nuevas: u.carpetas_nuevas,
        });
        self.trabajo = Trabajo::Deshacer;
        self.worker = Some(engine::spawn(p, s, Arc::clone(&self.shared)));
        self.status = "Devolviendo los archivos a su sitio original...".to_string();
    }

    /// Ventana que pregunta que hacer cuando un archivo esta abierto en otro programa.
    fn ui_pregunta(&mut self, ui: &mut egui::Ui) {
        let datos = {
            let p = self.shared.pregunta.lock().unwrap();
            p.as_ref()
                .map(|q| (q.archivo.clone(), q.procesos.clone()))
        };
        let Some((archivo, procesos)) = datos else {
            return;
        };

        let ctx = ui.ctx().clone();
        let mut respuesta: Option<crate::engine::Respuesta> = None;
        egui::Window::new("Un archivo esta abierto en otro programa")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&ctx, |ui| {
                ui.set_max_width(660.0);
                ui.label(
                    egui::RichText::new(
                        "Windows no deja mover este archivo porque otro programa lo tiene abierto:",
                    )
                    .strong(),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(crate::format::ellipsize(&archivo.to_string_lossy(), 92))
                        .monospace()
                        .small(),
                );
                ui.add_space(8.0);
                ui.label("Lo tiene abierto:");
                for p in &procesos {
                    ui.label(egui::RichText::new(format!("   - {}", p.descripcion())).strong());
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "Al cerrar y continuar se le pide al programa que se cierre (como pulsar su X) y, si no responde en unos segundos, se fuerza el cierre. Si tiene cambios sin guardar, se pueden perder.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(egui::RichText::new("Cerrar y continuar").strong())
                        .clicked()
                    {
                        respuesta = Some(crate::engine::Respuesta::CerrarYReintentar);
                    }
                    if ui.button("Saltar este archivo").clicked() {
                        respuesta = Some(crate::engine::Respuesta::Omitir);
                    }
                    if ui.button("Cancelar la operacion").clicked() {
                        respuesta = Some(crate::engine::Respuesta::Cancelar);
                    }
                });
            });

        if let Some(r) = respuesta {
            if let Some(q) = self.shared.pregunta.lock().unwrap().as_mut() {
                q.respuesta = Some(r);
            }
            self.shared.touch_now();
        }
    }

    /// Ventana que explica por que no se pudo volver atras.
    fn ui_aviso(&mut self, ui: &mut egui::Ui) {
        let Some(texto) = self.aviso_volver.clone() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let mut cerrar = false;
        egui::Window::new("No se pudo volver atras")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&ctx, |ui| {
                ui.set_max_width(620.0);
                ui.label(
                    egui::RichText::new("No se pudo deshacer el movimiento.").strong(),
                );
                ui.add_space(6.0);
                for linea in texto.lines() {
                    ui.label(linea);
                }
                ui.add_space(10.0);
                if ui.button("Entendido").clicked() {
                    cerrar = true;
                }
            });
        if cerrar {
            self.aviso_volver = None;
        }
    }

    /// Ventana para confirmar que se quiere volver atras.
    fn ui_deshacer(&mut self, ui: &mut egui::Ui) {
        if !self.confirmar_deshacer {
            return;
        }
        let Some(u) = &self.ultima else {
            self.confirmar_deshacer = false;
            return;
        };
        let total = u.statuses.iter().filter(|s| **s == EntryStatus::Hecho).count();
        let bytes: u64 = u
            .plan
            .entries
            .iter()
            .zip(u.statuses.iter())
            .filter(|(_, s)| **s == EntryStatus::Hecho)
            .map(|(e, _)| e.size)
            .sum();
        let carpetas = u.carpetas_nuevas.clone();
        let avisos = u.avisos.clone();

        let ctx = ui.ctx().clone();
        let mut hacer = false;
        let mut cancelar = false;
        egui::Window::new("Volver atras")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&ctx, |ui| {
                ui.set_max_width(640.0);
                ui.label(egui::RichText::new("Se va a deshacer el ultimo movimiento.").strong());
                ui.add_space(6.0);
                ui.label(format!(
                    "Se devolveran {} archivo(s) ({}) a su sitio original, comprobando otra vez que llegan bien.",
                    crate::format::num(total as u64),
                    crate::format::bytes(bytes)
                ));
                ui.add_space(4.0);
                if carpetas.is_empty() {
                    ui.label("El destino no pierde ninguna carpeta: no se creo ninguna nueva.");
                } else {
                    ui.label("Y despues se quitara del destino la carpeta que se creo en esta operacion:");
                    for c in &carpetas {
                        ui.label(
                            egui::RichText::new(c.to_string_lossy().to_string())
                                .monospace()
                                .small(),
                        );
                    }
                }
                if !avisos.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "Avisos que hubo durante el movimiento ({}):",
                            avisos.len()
                        ))
                        .small()
                        .strong(),
                    );
                    egui::ScrollArea::vertical()
                        .max_height(120.0)
                        .show(ui, |ui| {
                            for a in avisos.iter().take(40) {
                                ui.label(egui::RichText::new(a).small().weak());
                            }
                        });
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(egui::RichText::new("Si, volver atras").strong())
                        .clicked()
                    {
                        hacer = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        cancelar = true;
                    }
                });
            });

        if cancelar {
            self.confirmar_deshacer = false;
        }
        if hacer {
            self.confirmar_deshacer = false;
            self.hacer_deshacer();
        }
    }

    /// Pide a Windows que reabra la aplicacion con permisos de administrador.
    fn pedir_permisos(&mut self) {
        match crate::elevate::reiniciar_como_administrador() {
            Ok(()) => {
                // La instancia nueva ya trae los permisos: esta se cierra.
                let _ = self.settings.save();
                std::process::exit(0);
            }
            Err(e) => {
                self.pedir_admin = false;
                self.status = format!("No se pudo reiniciar como administrador: {}", e);
            }
        }
    }

    /// Ventana que aparece al arrancar pidiendo los permisos.
    fn ui_admin(&mut self, ui: &mut egui::Ui) {
        if !self.pedir_admin {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut cerrar = false;
        let mut reiniciar = false;
        let mut no_preguntar = false;
        egui::Window::new("Ejecutar como administrador")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(&ctx, |ui| {
                ui.set_max_width(620.0);
                ui.label(
                    egui::RichText::new("Rust-Movee no se esta ejecutando como administrador.").strong(),
                );
                ui.add_space(6.0);
                ui.label(
                    "Con permisos normales la aplicacion funciona para casi todo, pero al mover archivos \
                     de carpetas protegidas por Windows (Program Files, la carpeta de Windows, htdocs de \
                     XAMPP, carpetas de otro usuario...) Windows responde Acceso denegado y el original \
                     no se puede borrar.",
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "Con permisos de administrador, Windows mostrara su aviso de siempre y la \
                         aplicacion se abrira de nuevo ya con todos los permisos.\n\n\
                         Si prefieres no darlos, puedes seguir usandola con normalidad: solo fallaran \
                         esas carpetas protegidas.",
                    )
                    .small()
                    .weak(),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(egui::RichText::new("Reiniciar como administrador").strong())
                        .on_hover_text("Windows te pedira permiso; es el aviso azul de siempre.")
                        .clicked()
                    {
                        reiniciar = true;
                    }
                    if ui.button("Continuar sin permisos").clicked() {
                        cerrar = true;
                    }
                    if ui
                        .button("No volver a preguntar")
                        .on_hover_text("Podras volver a pedirlos con el boton de la barra superior.")
                        .clicked()
                    {
                        no_preguntar = true;
                        cerrar = true;
                    }
                });
            });
        if no_preguntar {
            self.settings.no_preguntar_admin = true;
            self.settings_dirty = true;
        }
        if cerrar {
            self.pedir_admin = false;
        }
        if reiniciar {
            self.pedir_permisos();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Arrastrar y soltar desde el Explorador de Windows.
        let soltados: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|d| Some(d.path().to_path_buf()))
                .collect()
        });
        if !soltados.is_empty() {
            for p in soltados {
                if !self.sources.iter().any(|s| disk::normalize(s) == disk::normalize(&p)) {
                    self.sources.push(p);
                }
            }
            self.settings_dirty = true;
            self.status = "Origen anadido arrastrando. Pulsa Analizar si no se actualiza solo.".to_string();
        }

        self.poll_scan();
        self.poll_worker();
        self.auto_analyze_if_due(false);

        if self.drives_checked.elapsed() > std::time::Duration::from_secs(10) {
            self.drives = disk::list_drives();
            self.drives_checked = Instant::now();
        }
        if self.settings_dirty && self.last_save.elapsed() > std::time::Duration::from_secs(2) {
            let _ = self.settings.save();
            self.settings_dirty = false;
            self.last_save = Instant::now();
        }

        self.ui_top(ui);
        self.ui_bottom(ui);
        self.ui_side(ui);
        self.ui_center(ui);
        self.ui_help(ui);
        self.ui_admin(ui);
        self.ui_deshacer(ui);
        self.ui_aviso(ui);
        self.ui_pregunta(ui);

        if self.shared.snapshot().phase.running() || self.scanning {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }
}

const AYUDA: &[(&str, &str)] = &[
    (
        "Que hace esta aplicacion",
        "Rust-Movee mueve o copia archivos y carpetas de un disco a otro de forma segura, con una \
         ventana en la que ves en todo momento que se esta haciendo. Esta escrita en Rust y no necesita \
         instalar nada mas: es un unico archivo .exe.",
    ),
    (
        "1. Origen: de donde salen los archivos",
        "Pulsa \"Anadir carpeta...\" para elegir una carpeta completa, o \"Anadir archivos...\" para \
         elegir archivos sueltos. Puedes anadir varias entradas: se trataran todas de una vez. Tambien \
         puedes arrastrar carpetas o archivos desde el Explorador de Windows y soltarlos sobre esta ventana.",
    ),
    (
        "2. Destino: a donde van",
        "Pulsa \"Elegir carpeta destino...\". Puede estar en otro disco (D:, E:, un pendrive o una carpeta \
         de red). Si la carpeta no existe, se crea sola. Debajo veras el espacio libre que queda en ese \
         disco y un aviso si no cabe todo lo que has seleccionado.",
    ),
    (
        "3. Mover o copiar",
        "MOVER: los archivos pasan al destino y se borran del origen. Si origen y destino estan en el MISMO \
         disco, mover es instantaneo (Windows solo cambia la ubicacion, no copia datos). Si estan en discos \
         distintos, hay que copiar y despues borrar.\n\n\
         COPIAR: se hace una copia y el original se queda donde estaba. Util para respaldos.",
    ),
    (
        "4. Verificacion: la parte que evita sustos",
        "Al mover entre discos distintos, el original solo se borra despues de que la copia este completa. \
         Pero \"completa\" puede significar tres cosas:\n\n\
         • Sin verificar: se copian los bytes y ya. Es lo mas rapido y lo menos seguro.\n\
         • Verificar tamano: se comprueba que la copia ocupa lo mismo. Rapido y detecta copias cortadas.\n\
         • Verificar SHA-256: se calculan las huellas digitales del original y de la copia y se comparan. \
         Si coinciden, los datos son identicos. Es lo recomendado cuando vas a borrar el original.\n\n\
         El ajuste rapido \"Seguro\" activa SHA-256 y las preguntas ante choques.",
    ),
    (
        "5. Choques: el archivo ya existe en el destino",
        "• Preguntar: antes de empezar veras en la tabla que archivos chocan y eliges que hacer con cada uno \
         (o aplicas la misma decision a todos con un boton).\n\
         • Sobrescribir: se reemplaza el del destino. El contenido anterior se pierde.\n\
         • Omitir: no se toca el destino y el original tampoco se borra.\n\
         • Renombrar: la copia se guarda como \"foto (1).jpg\", \"foto (2).jpg\"... y no se pierde nada.",
    ),
    (
        "6. Filtros: elegir que archivos entran",
        "Puedes limitar por extensiones (\".jpg, .png\"), excluir extensiones, excluir nombres con comodines \
         (* = cualquier cosa, ? = un caracter), limitar por tamano minimo o maximo, y saltar archivos ocultos \
         o de sistema. Lo que no pase el filtro simplemente no se tiene en cuenta.",
    ),
    (
        "7. Nada se pierde a medias",
        "Cada archivo se copia primero a un archivo temporal en la carpeta de destino y solo cuando la copia \
         esta completa y verificada se le pone el nombre definitivo. Si pulsas Cancelar a mitad, el temporal \
         se borra y el destino queda limpio. Y el original jamas se borra antes de tiempo.",
    ),
    (
        "8. Papelera de reciclaje",
        "Si activas \"Borrar el original a la Papelera\" (en Ajustes avanzados) los archivos no se borran del \
         todo: van a la Papelera de Windows y puedes recuperarlos. Es mas lento y desactiva el movimiento \
         instantaneo.",
    ),
    (
        "9. Simulacion",
        "Con \"SIMULACION\" activada, la aplicacion recorre todo, te dice exactamente cuantos archivos y \
         cuantos bytes se tratarian, y no toca ni un solo archivo. Es la mejor forma de comprobar los ajustes \
         la primera vez.",
    ),
    (
        "10. Pausar, cancelar y reanudar",
        "Durante el trabajo puedes pulsar Pausar (el archivo en curso se queda quieto) y Reanudar. Cancelar \
         detiene la operacion en cuanto termina el archivo en curso: lo ya hecho sigue hecho, y no queda nada \
         a medias gracias al archivo temporal.",
    ),
    (
        "11. Dejar la ruta original funcionando (mover y enlazar)",
        "Es la opcion pensada para juegos, programas o carpetas que ocupan mucho y quieres llevar a \
         otro disco sin que nada se entere.\n\n\
         Al activarla, despues de mover aparece en la ubicacion original un ENLACE de directorio de \
         Windows (un junction). Un enlace es como un acceso directo transparente: ocupa practicamente \
         nada y se abre exactamente igual que la carpeta de antes, pero los archivos ya estan en el \
         otro disco. Windows, los accesos directos, los juegos y los programas siguen encontrando \
         todo donde siempre.\n\n\
         Ejemplo: mueves C:\\Juegos\\MiJuego a D:\\Juegos y se crea el enlace \
         C:\\Juegos\\MiJuego -> D:\\Juegos\\MiJuego. Abres la ruta antigua y funciona; el espacio \
         libre se recupera en C:.\n\n\
         Cosas que conviene saber:\n\
         - Necesita que el disco de la ruta original sea NTFS (no exFAT ni FAT32) y que el destino \
         sea una carpeta local, no de red.\n\
         - No hace falta ser administrador (a diferencia de los enlaces simbolicos).\n\
         - El enlace se crea solo si TODOS los archivos de esa carpeta se movieron. Si algo fallo o \
         un filtro dejo archivos atras, la aplicacion no crea el enlace y te lo dice: asi nunca \
         esconde datos.\n\
         - Para deshacerlo: borra la carpeta enlazada (solo se borra el enlace) y vuelve a mover los \
         datos a su sitio.\n\
         - Algunos juegos con protecciones anti-trampas y algunas actualizaciones de Windows pueden \
         no llevarse bien con los enlaces; en ese caso, mueve sin enlace.\n\n\
         Enlaces que ya habia DENTRO de la carpeta: si el proyecto traia enlaces (por ejemplo un \
         storage:link de Laravel), la aplicacion no los atraviesa (asi no duplica datos) pero los \
         recrea en el destino y los reubica si apuntaban a algo que tambien se movio.\n\n\
         Si al terminar no aparece el enlace, la barra de estado lo avisa y el registro explica el \
         motivo. Lo mas habitual: el origen no quedo vacio (quedaron archivos sin mover) o el disco \
         no es NTFS. Tambien puedes volver a analizar esa misma carpeta y pulsar INICIAR: aunque ya \
         no haya archivos, la aplicacion creara solo el enlace que falta.",
    ),
    (
        "12. Permisos de administrador",
        "Rust-Movee solo necesita permisos de administrador para algunas carpetas: las que Windows \
         protege (Program Files, la carpeta de Windows, htdocs de XAMPP, carpetas de otro usuario...). \
         Si mueves archivos de ahi sin permisos, Windows responde Acceso denegado al borrar el original \
         y el archivo se queda donde estaba (la copia si llega al destino, asi que no se pierde nada).\n\n\
         Por eso, al abrir la aplicacion te lo pregunta una vez: pulsa Reiniciar como administrador y \
         Windows te pedira permiso. Si dices que no, puedes seguir usandola: solo fallaran esas \
         carpetas protegidas.\n\n\
         Puedes cambiarlo cuando quieras con el boton de la barra superior (aparece siempre que la \
         aplicacion no tenga los permisos).",
    ),
    (
        "13. Al terminar: la lista y volver atras",
        "Cuando un movimiento termina BIEN (sin errores ni avisos), la carpeta que acabas de mover se \
         quita sola de la lista de origen, como si pulsaras su x: ya no hace falta tenerla ahi.\n\n\
         Si hubo cualquier error o aviso, la carpeta se queda en la lista por si quieres reintentar, y \
         aparece el boton Volver atras.\n\n\
         Volver atras deshace el ultimo movimiento: devuelve al origen todos los archivos que si se \
         movieron (comprobando otra vez que llegan bien) y despues quita del destino las carpetas que \
         se crearon en esa operacion, para que el destino quede como estaba. Lo que no se pudo mover \
         no se toca.\n\n\
         Antes de hacerlo se abre una ventana que dice cuantos archivos va a devolver y que carpetas \
         va a quitar del destino, para que no haya sorpresas.",
    ),
    (
        "14. Si un archivo esta abierto en otro programa",
        "A veces Windows no deja mover un archivo porque otro programa lo tiene abierto (un navegador, \
         un editor, un reproductor...). Ahora la aplicacion averigua QUE programa es (con la misma API \
         que usa Windows para sus avisos de archivo en uso) y te lo dice en una ventana, en vez de \
         dejar solo un error.\n\n\
         Puedes elegir:\n\
         - Cerrar y continuar: se le pide al programa que se cierre (como pulsar su X) y, si no responde \
         en unos segundos, se fuerza el cierre. Si tiene cambios sin guardar, se pueden perder.\n\
         - Saltar este archivo: ese archivo se queda sin mover y la operacion sigue con los demas.\n\
         - Cancelar la operacion: se para todo.\n\n\
         La pregunta se hace una vez por cada archivo que este abierto.",
    ),
    (
        "15. Donde se guardan tus ajustes",
        "En %APPDATA%\\RustMovee\\config.json. La aplicacion recuerda asi todas tus preferencias entre \
         sesiones. Puedes borrar ese archivo si quieres volver a los valores de fabrica.",
    ),
];

#[cfg(test)]
mod tests {
    use super::AYUDA;

    /// Los textos largos se escriben con continuaciones de linea. Si alguna barra se
    /// queda dentro del texto, el usuario la ve; esta prueba lo detecta.
    #[test]
    fn los_textos_de_ayuda_se_ven_limpios() {
        for (titulo, cuerpo) in AYUDA {
            assert!(
                !cuerpo.contains("\\n"),
                "el texto de '{}' tiene un salto de linea sin interpretar",
                titulo
            );
            assert!(
                !cuerpo.contains("\\\n"),
                "el texto de '{}' tiene una barra de continuacion visible: {}",
                titulo,
                &cuerpo[..cuerpo.len().min(120)]
            );
        }
    }
}

