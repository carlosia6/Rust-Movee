//! Rust-Movee: movedor de archivos entre discos para Windows, con interfaz grafica.
//!
//! Uso normal: ejecuta `RustMovee.exe` y usa la ventana.
//! Modo de prueba: `RustMovee.exe --self-test` comprueba el motor sin abrir ventana.

// En la version final no queremos una ventana negra de consola detras.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod app;
mod config;
mod disk;
mod elevate;
mod engine;
mod format;
mod link;
mod plan;
mod procesos;
mod selftest;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    instalar_gancho_de_panico();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--self-test" || a == "-t") {
        std::process::exit(selftest::run());
    }
    if args.iter().any(|a| a == "--help" || a == "-h" || a == "/?") {
        ayuda_de_consola();
        return Ok(());
    }

    let titulo = "Rust-Movee - mover archivos entre discos";
    // OpenGL (glow) por defecto: es el que funciona en el mayor numero de equipos.
    // Con RUST_MOVEE_RENDERER=wgpu se puede probar el otro renderizador.
    let renderizador = match std::env::var("RUST_MOVEE_RENDERER")
        .unwrap_or_default()
        .to_lowercase()
        .as_str()
    {
        "wgpu" => eframe::Renderer::Wgpu,
        _ => eframe::Renderer::Glow,
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1240.0, 860.0])
        .with_min_inner_size([980.0, 640.0])
        .with_title(titulo);
    if let Some(icono) = icono_ventana() {
        viewport = viewport.with_icon(icono);
    }
    let opciones = eframe::NativeOptions {
        renderer: renderizador,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        titulo,
        opciones,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )?;
    Ok(())
}

/// Icono de la ventana y de la barra de tareas (el mismo que lleva el ejecutable).
fn icono_ventana() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/logo/logo.png");
    let imagen = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (ancho, alto) = imagen.dimensions();
    Some(egui::IconData {
        rgba: imagen.into_raw(),
        width: ancho,
        height: alto,
    })
}

fn ayuda_de_consola() {
    println!(
        "Rust-Movee - mover archivos entre discos (Windows)\n\
         \n\
         Uso:\n\
           RustMovee.exe                 abre la ventana\n\
           RustMovee.exe --self-test     comprueba el motor sin ventana (pruebas)\n\
           RustMovee.exe --help          muestra esta ayuda\n\
         \n\
         Configuracion guardada en: {}\n",
        config::config_path().display()
    );
}

/// Si algo falla de forma inesperada, dejamos la explicacion en un archivo.
fn instalar_gancho_de_panico() {
    let anterior = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let dir = config::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let ruta = dir.join("ultimo-error.txt");
        let texto = format!(
            "Rust-Movee encontro un error inesperado.\n\n{}\n",
            info
        );
        let _ = std::fs::write(&ruta, texto);
        anterior(info);
    }));
}
