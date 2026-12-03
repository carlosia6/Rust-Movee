//! Prueba automatica de extremo a extremo del motor, sin abrir ventana.
//!
//! Se ejecuta con `RustMovee.exe --self-test` y devuelve 0 si todo esta bien.
//! Comprueba de verdad: crea archivos, los mueve y los copia entre carpetas,
//! verifica el contenido y cuenta los fallos.

use crate::config::{Conflict, Mode, Settings, Verify};
use crate::engine::{self, Shared};
use crate::plan;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

fn main_dir() -> PathBuf {
    std::env::temp_dir().join(format!("rust-movee-selftest-{}", std::process::id()))
}

pub fn run() -> i32 {
    let base = main_dir();
    let _ = std::fs::remove_dir_all(&base);
    if let Err(e) = std::fs::create_dir_all(&base) {
        eprintln!("No se pudo crear la carpeta de prueba {}: {}", base.display(), e);
        return 2;
    }
    println!("=== Rust-Movee: prueba automatica ===");
    println!("Carpeta de trabajo: {}", base.display());

    let mut fallos = 0;
    fallos += caso_mover_entre_volumenes(&base);
    fallos += caso_copiar_y_renombrar(&base);
    fallos += caso_simulacion(&base);
    fallos += caso_cancelar(&base);
    fallos += caso_origen_dentro_del_destino(&base);
    fallos += caso_enlace_original(&base);
    fallos += caso_enlace_interno(&base);
    fallos += caso_volver_atras(&base);
    fallos += caso_volver_atras_con_enlace(&base);
    fallos += caso_archivo_abierto(&base);

    let _ = std::fs::remove_dir_all(&base);

    println!();
    if fallos == 0 {
        println!("RESULTADO: TODO CORRECTO (0 fallos)");
        0
    } else {
        println!("RESULTADO: {} COMPROBACION(ES) FALLIDA(S)", fallos);
        1
    }
}

// ---------------------------------------------------------------------------

fn caso_mover_entre_volumenes(base: &Path) -> u32 {
    println!("\n-- Caso 1: MOVER con verificacion SHA-256 (forzando copiar+borrar) --");
    let origen = base.join("c1_origen");
    let destino = base.join("c1_destino");
    preparar(&origen);
    std::fs::create_dir_all(&destino).unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Sha256;
    s.conflict = Conflict::Omitir;
    s.force_copy = true; // simula discos distintos

    let (plan, shared) = analizar(&origen, &destino, &s);
    let antes = huellas(&origen);
    ejecutar(plan, s.clone(), shared.clone());

    let mut fallos = 0;
    let st = shared.snapshot();
    fallos += comprobar(st.ok >= 3, &format!("se movieron los archivos (ok={})", st.ok));
    fallos += comprobar(st.failed == 0, &format!("sin errores (failed={})", st.failed));
    fallos += comprobar(!origen.join("a.txt").exists(), "el original a.txt ya no esta");
    fallos += comprobar(destino.join("a.txt").exists(), "a.txt llego al destino");
    fallos += comprobar(
        destino.join("sub").join("b.bin").exists(),
        "la subcarpeta se recreo (sub/b.bin)",
    );
    fallos += comprobar(
        destino.join("sub").join("deep").join("c.txt").exists(),
        "se recreo sub/deep/c.txt",
    );
    let despues = huellas(&destino);
    fallos += comprobar(
        antes == despues,
        "el contenido del destino es identico al del origen (SHA-256)",
    );
    fallos += comprobar(
        !hay_temporales(&destino),
        "no quedaron archivos temporales en el destino",
    );
    fallos += comprobar(
        !destino.join("basura.tmp").exists() && origen.join("basura.tmp").exists(),
        "el filtro dejo fuera basura.tmp: no viajo al destino y sigue en el origen",
    );
    imprimir(fallos);
    fallos
}

fn caso_copiar_y_renombrar(base: &Path) -> u32 {
    println!("\n-- Caso 2: COPIAR con choque de nombres y politica Renombrar --");
    let origen = base.join("c2_origen");
    let destino = base.join("c2_destino");
    std::fs::create_dir_all(&origen).unwrap();
    std::fs::create_dir_all(&destino).unwrap();
    std::fs::write(origen.join("informe.txt"), b"version nueva").unwrap();
    std::fs::write(destino.join("informe.txt"), b"version vieja").unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Copiar;
    s.verify = Verify::Tamano;
    s.conflict = Conflict::Renombrar;

    let (plan, shared) = analizar(&origen, &destino, &s);
    ejecutar(plan, s.clone(), shared.clone());

    let mut fallos = 0;
    let st = shared.snapshot();
    fallos += comprobar(st.ok == 1, &format!("se copio 1 archivo (ok={})", st.ok));
    fallos += comprobar(origen.join("informe.txt").exists(), "el original sigue ahi (era copiar)");
    fallos += comprobar(destino.join("informe.txt").exists(), "el archivo viejo sigue ahi");
    fallos += comprobar(
        destino.join("informe (1).txt").exists(),
        "la copia se guardo como 'informe (1).txt'",
    );
    fallos += comprobar(
        std::fs::read(destino.join("informe.txt")).unwrap() == b"version vieja",
        "no se toco el archivo viejo",
    );
    fallos += comprobar(
        std::fs::read(destino.join("informe (1).txt")).unwrap() == b"version nueva",
        "la copia nueva tiene el contenido del origen",
    );
    imprimir(fallos);
    fallos
}

fn caso_simulacion(base: &Path) -> u32 {
    println!("\n-- Caso 3: SIMULACION (no debe tocar nada) --");
    let origen = base.join("c3_origen");
    let destino = base.join("c3_destino");
    std::fs::create_dir_all(&origen).unwrap();
    std::fs::create_dir_all(&destino).unwrap();
    std::fs::write(origen.join("dato.bin"), vec![7u8; 4096]).unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Sha256;
    s.dry_run = true;

    let (plan, shared) = analizar(&origen, &destino, &s);
    ejecutar(plan, s.clone(), shared.clone());

    let mut fallos = 0;
    fallos += comprobar(origen.join("dato.bin").exists(), "el origen sigue intacto");
    fallos += comprobar(
        !destino.join("dato.bin").exists(),
        "no se creo nada en el destino",
    );
    let st = shared.snapshot();
    fallos += comprobar(st.failed == 0, "sin errores en la simulacion");
    imprimir(fallos);
    fallos
}

fn caso_cancelar(base: &Path) -> u32 {
    println!("\n-- Caso 4: CANCELAR a mitad (no debe dejar restos ni borrar el original) --");
    let origen = base.join("c4_origen");
    let destino = base.join("c4_destino");
    std::fs::create_dir_all(&origen).unwrap();
    std::fs::create_dir_all(&destino).unwrap();
    let grande = origen.join("grande.bin");
    std::fs::write(&grande, vec![3u8; 24 * 1024 * 1024]).unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Sha256;
    s.force_copy = true;
    s.speed_limit_mbps = 4.0; // 24 MB a 4 MB/s: hay tiempo de sobra para cancelar
    s.buffer_kb = 256;

    let (plan, shared) = analizar(&origen, &destino, &s);
    let shared2 = Arc::clone(&shared);
    let s2 = s.clone();
    let hilo = std::thread::spawn(move || engine::run_blocking(plan, s2, shared2));
    std::thread::sleep(std::time::Duration::from_millis(600));
    shared.cancel.store(true, Ordering::SeqCst);
    let _ = hilo.join();

    let mut fallos = 0;
    let st = shared.snapshot();
    fallos += comprobar(
        st.phase == crate::engine::Phase::Cancelado,
        &format!("quedo marcado como cancelado (fase={:?})", st.phase),
    );
    fallos += comprobar(grande.exists(), "el archivo original NO se borro");
    fallos += comprobar(
        std::fs::metadata(&grande).unwrap().len() == 24 * 1024 * 1024,
        "el original conserva su tamano",
    );
    fallos += comprobar(
        !destino.join("grande.bin").exists(),
        "no quedo un archivo a medias en el destino",
    );
    fallos += comprobar(
        !hay_temporales(&destino),
        "no quedaron temporales en el destino",
    );
    imprimir(fallos);
    fallos
}

fn caso_origen_dentro_del_destino(base: &Path) -> u32 {
    println!("\n-- Caso 5: PROTECCION (destino dentro del origen debe rechazarse) --");
    let origen = base.join("c5_origen");
    std::fs::create_dir_all(origen.join("sub")).unwrap();
    std::fs::write(origen.join("x.txt"), b"hola").unwrap();

    let s = Settings::default();
    let res = plan::build(&[origen.clone()], &origen.join("sub"), &s, "test".to_string());
    let mut fallos = 0;
    fallos += comprobar(res.is_err(), "el analisis se rechaza con un error claro");
    if let Err(e) = &res {
        println!("      mensaje: {}", e);
    }
    imprimir(fallos);
    fallos
}

fn caso_enlace_original(base: &Path) -> u32 {
    println!("\n-- Caso 6: MOVER dejando la ruta original como enlace al disco nuevo --");
    let origen = base.join("c6_origen");
    let destino = base.join("c6_destino");
    std::fs::create_dir_all(origen.join("juego").join("datos")).unwrap();
    std::fs::write(
        origen.join("juego").join("datos").join("nivel1.bin"),
        vec![9u8; 5000],
    )
    .unwrap();
    std::fs::create_dir_all(&destino).unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Sha256;
    s.conflict = Conflict::Sobrescribir;
    s.force_copy = true; // simula que es otro disco
    s.link_back = true; // la opcion nueva

    let (plan, shared) = analizar(&origen.join("juego"), &destino, &s);
    ejecutar(plan, s.clone(), shared.clone());

    let enlace = origen.join("juego");
    let real = destino.join("juego");
    let mut fallos = 0;
    let st = shared.snapshot();

    fallos += comprobar(st.failed == 0, &format!("sin errores (failed={})", st.failed));
    fallos += comprobar(
        real.join("datos").join("nivel1.bin").exists(),
        "los datos quedaron en el disco nuevo (destino/juego/datos/nivel1.bin)",
    );
    fallos += comprobar(
        std::fs::symlink_metadata(&enlace).is_ok(),
        "la ruta original vuelve a existir",
    );
    fallos += comprobar(
        crate::link::es_enlace(&enlace),
        "la ruta original es un enlace (junction), no una carpeta normal",
    );
    fallos += comprobar(
        std::fs::read(enlace.join("datos").join("nivel1.bin"))
            .map(|d| d.len() == 5000)
            .unwrap_or(false),
        "el archivo se lee por la ruta ORIGINAL (Windows resuelve el enlace)",
    );
    let escrito = std::fs::write(enlace.join("prueba.txt"), b"escrito por la ruta antigua");
    fallos += comprobar(
        escrito.is_ok()
            && std::fs::read(real.join("prueba.txt"))
                .map(|d| d == b"escrito por la ruta antigua")
                .unwrap_or(false),
        "escribir por la ruta original escribe en el disco nuevo",
    );

    // Quitar el enlace antes de borrar la carpeta de pruebas.
    let _ = std::fs::remove_dir(&enlace);
    if fallos > 0 {
        println!("      --- registro del motor ---");
        for l in &shared.snapshot().log {
            println!("      [{}] {}", l.level.tag(), l.msg);
        }
        println!("      --- enlaces previstos en el plan ---");
        println!("      (plan recalculado con los mismos ajustes)");
        if let Ok(p2) = plan::build(
            &[origen.join("juego")],
            &destino,
            &s,
            "diagnostico".to_string(),
        ) {
            for l in &p2.links {
                println!(
                    "      {} -> {}  posible={} {}",
                    l.source.display(),
                    l.target.display(),
                    l.posible(),
                    l.motivo
                );
            }
        }
    }
    imprimir(fallos);
    fallos
}

fn caso_enlace_interno(base: &Path) -> u32 {
    println!("\n-- Caso 7: carpeta con un enlace DENTRO (estilo Laravel storage:link) --");
    let origen = base.join("c7_origen");
    let proyecto = origen.join("proyecto");
    let destino = base.join("c7_destino");

    // backend\storage\app\public\archivo.txt  (destino real del enlace)
    let almacen = proyecto
        .join("backend")
        .join("storage")
        .join("app")
        .join("public");
    std::fs::create_dir_all(&almacen).unwrap();
    std::fs::write(almacen.join("archivo.txt"), b"contenido almacenado").unwrap();
    // backend\public\storage  -> junction al almacen
    let publico = proyecto.join("backend").join("public");
    std::fs::create_dir_all(&publico).unwrap();
    let enlace_del_origen = publico.join("storage");
    crate::link::crear_junction(&enlace_del_origen, &almacen)
        .expect("el junction de prueba deberia crearse");
    // frontend
    std::fs::create_dir_all(proyecto.join("frontend")).unwrap();
    std::fs::write(proyecto.join("frontend").join("index.html"), b"<html></html>").unwrap();
    std::fs::create_dir_all(&destino).unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Sha256;
    s.conflict = Conflict::Sobrescribir;
    s.force_copy = true;
    s.link_back = true;

    let (plan, shared) = analizar(&proyecto, &destino, &s);
    ejecutar(plan, s.clone(), shared.clone());

    let enlace_nuevo = destino
        .join("proyecto")
        .join("backend")
        .join("public")
        .join("storage");
    let raiz_original = origen.join("proyecto");
    let mut fallos = 0;

    fallos += comprobar(
        std::fs::read(almacen_destino(&destino).join("archivo.txt"))
            .map(|d| d == b"contenido almacenado")
            .unwrap_or(false),
        "los datos reales llegaron al destino",
    );
    fallos += comprobar(
        std::fs::symlink_metadata(&enlace_nuevo).is_ok(),
        "el enlace que habia DENTRO del origen se recreo en el destino",
    );
    fallos += comprobar(
        crate::link::es_junction(&enlace_nuevo),
        "y sigue siendo un junction de directorio",
    );
    fallos += comprobar(
        crate::link::destino_del_enlace(&enlace_nuevo)
            .map(|d| {
                let d = d.to_lowercase();
                d.contains("c7_destino") && d.ends_with("public")
            })
            .unwrap_or(false),
        "y apunta a la NUEVA ubicacion en el destino (reubicado, no al disco viejo)",
    );
    fallos += comprobar(
        std::fs::read(enlace_nuevo.join("archivo.txt"))
            .map(|d| d == b"contenido almacenado")
            .unwrap_or(false),
        "el archivo se lee a traves del enlace recreado",
    );
    fallos += comprobar(
        crate::link::es_junction(&raiz_original),
        "la ruta original es ahora un enlace al disco nuevo",
    );
    fallos += comprobar(
        std::fs::read(
            raiz_original
                .join("backend")
                .join("public")
                .join("storage")
                .join("archivo.txt"),
        )
        .map(|d| d == b"contenido almacenado")
        .unwrap_or(false),
        "se lee el archivo por la RUTA ORIGINAL, atravesando los dos enlaces",
    );

    let _ = std::fs::remove_dir(&raiz_original);
    if fallos > 0 {
        println!("      --- registro del motor ---");
        for l in &shared.snapshot().log {
            if l.level != crate::engine::Level::Info {
                println!("      [{}] {}", l.level.tag(), l.msg);
            }
        }
    }
    imprimir(fallos);
    fallos
}

fn almacen_destino(destino: &Path) -> std::path::PathBuf {
    destino
        .join("proyecto")
        .join("backend")
        .join("storage")
        .join("app")
        .join("public")
}

fn caso_volver_atras(base: &Path) -> u32 {
    println!("\n-- Caso 8: VOLVER ATRAS (deshacer el movimiento) --");
    let origen = base.join("c8_origen");
    let destino = base.join("c8_destino"); // no existe: la creara el movimiento
    std::fs::create_dir_all(origen.join("sub")).unwrap();
    std::fs::write(origen.join("uno.txt"), b"archivo uno").unwrap();
    std::fs::write(origen.join("sub").join("dos.bin"), vec![5u8; 4000]).unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Sha256;
    s.conflict = Conflict::Sobrescribir;
    s.force_copy = true;
    s.link_back = false;

    // 1) El movimiento normal
    let (plan, shared) = analizar(&origen, &destino, &s);
    ejecutar(plan.clone(), s.clone(), shared.clone());

    let mut fallos = 0;
    let st = shared.snapshot();
    fallos += comprobar(st.failed == 0, "el movimiento salio bien");
    fallos += comprobar(
        destino.join("uno.txt").exists() && destino.join("sub").join("dos.bin").exists(),
        "los dos archivos estan en el destino",
    );
    fallos += comprobar(
        plan.destino_raiz_nuevo && plan.bases_nuevas.first().copied().unwrap_or(false),
        "quedo apuntado que las carpetas del destino las creamos nosotros",
    );

    // 2) Se sabe que la carpeta se movio entera
    let statuses = shared.status.read().unwrap().clone();
    let completas = plan::fuentes_completadas(&plan, &statuses);
    fallos += comprobar(completas.len() == 1, "el analisis sabe que la carpeta se movio entera");

    // 3) Volver atras
    let (entradas, avisos) = plan::plan_de_vuelta(&plan, &statuses);
    fallos += comprobar(
        entradas.len() == 2 && avisos.is_empty(),
        &format!("hay 2 archivos que devolver ({} avisos)", avisos.len()),
    );

    let mut vuelta = plan::Plan::default();
    vuelta.dest_root = destino.clone();
    vuelta.bases = plan.bases.clone();
    vuelta.bases_nuevas = plan.bases_nuevas.clone();
    vuelta.destino_raiz_nuevo = plan.destino_raiz_nuevo;
    vuelta.total_files = entradas.len() as u64;
    vuelta.total_bytes = entradas.iter().map(|e| e.size).sum();
    vuelta.dirs = plan::carpetas_del_destino(&entradas, &plan);
    vuelta.entries = entradas;

    let shared_vuelta = Shared::new();
    ejecutar(vuelta, s.clone(), shared_vuelta.clone());

    let sv = shared_vuelta.snapshot();
    fallos += comprobar(sv.failed == 0, "la vuelta atras salio bien");
    fallos += comprobar(origen.join("uno.txt").exists(), "uno.txt volvio al origen");
    fallos += comprobar(
        origen.join("sub").join("dos.bin").exists(),
        "sub\\dos.bin volvio al origen",
    );
    fallos += comprobar(
        !destino.join("uno.txt").exists() && !destino.join("sub").exists(),
        "el destino se quedo limpio (sin los archivos ni las subcarpetas)",
    );
    fallos += comprobar(!destino.exists(), "y la carpeta que creamos en el destino se quito");

    imprimir(fallos);
    fallos
}
fn caso_volver_atras_con_enlace(base: &Path) -> u32 {
    println!("\n-- Caso 9: VOLVER ATRAS cuando la ruta original quedo como enlace --");
    let origen = base.join("c9_origen");
    let destino = base.join("c9_destino");
    std::fs::create_dir_all(origen.join("juego")).unwrap();
    std::fs::write(origen.join("juego").join("dato.txt"), b"contenido").unwrap();

    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Sha256;
    s.conflict = Conflict::Sobrescribir;
    s.force_copy = true;
    s.link_back = true; // se deja enlace en la ruta original (el caso del fallo)

    let (plan, shared) = analizar(&origen.join("juego"), &destino, &s);
    ejecutar(plan.clone(), s.clone(), shared.clone());

    let enlace = origen.join("juego");
    let real = destino.join("juego");
    let mut fallos = 0;
    let st = shared.snapshot();
    fallos += comprobar(st.failed == 0, "el movimiento salio bien");
    fallos += comprobar(
        crate::link::es_enlace(&enlace),
        "la ruta original quedo como enlace al disco nuevo",
    );
    fallos += comprobar(real.join("dato.txt").exists(), "los datos estan en el destino");

    let statuses = shared.status.read().unwrap().clone();

    // 1) Tal cual estaba antes del arreglo: con el enlace puesto no habia nada que devolver.
    let (sin_quitar, avisos_sin) = plan::plan_de_vuelta(&plan, &statuses);
    fallos += comprobar(
        sin_quitar.is_empty(),
        &format!(
            "con el enlace puesto no se puede devolver nada ({} avisos) <- el fallo original",
            avisos_sin.len()
        ),
    );

    // 2) Quitando el enlace (lo que ahora hace el boton), si se puede.
    let quitados = plan::quitar_enlaces_de_la_ruta_original(&plan);
    fallos += comprobar(quitados == 1, "se quito el enlace de la ruta original");
    fallos += comprobar(!enlace.exists(), "la ruta original ya no existe");

    let (entradas, avisos) = plan::plan_de_vuelta(&plan, &statuses);
    fallos += comprobar(
        entradas.len() == 1 && avisos.is_empty(),
        &format!("ahora si hay 1 archivo que devolver ({} avisos)", avisos.len()),
    );

    // 3) La vuelta atras de verdad.
    let mut vuelta = plan::Plan::default();
    vuelta.dest_root = destino.clone();
    vuelta.bases = plan.bases.clone();
    vuelta.bases_nuevas = plan.bases_nuevas.clone();
    vuelta.destino_raiz_nuevo = plan.destino_raiz_nuevo;
    vuelta.total_files = entradas.len() as u64;
    vuelta.total_bytes = entradas.iter().map(|e| e.size).sum();
    vuelta.dirs = plan::carpetas_del_destino(&entradas, &plan);
    vuelta.entries = entradas;

    let sv = Shared::new();
    ejecutar(vuelta, s.clone(), sv.clone());

    fallos += comprobar(sv.snapshot().failed == 0, "la vuelta atras salio bien");
    fallos += comprobar(
        enlace.join("dato.txt").exists(),
        "el archivo volvio a su ruta original (ya como carpeta de verdad)",
    );
    fallos += comprobar(!crate::link::es_enlace(&enlace), "y la ruta original ya no es un enlace");
    fallos += comprobar(!real.exists(), "la carpeta nueva del destino se quito");

    imprimir(fallos);
    fallos
}
fn caso_archivo_abierto(base: &Path) -> u32 {
    println!("\n-- Caso 10: archivo abierto en otro programa (se avisa y se cierra) --");
    let origen = base.join("c10_origen");
    let destino = base.join("c10_destino");
    std::fs::create_dir_all(&origen).unwrap();
    let bloqueado = origen.join("bloqueado.txt");
    std::fs::write(&bloqueado, b"contenido bloqueado").unwrap();
    std::fs::write(origen.join("libre.txt"), b"sin problemas").unwrap();

    // Un proceso aparte que deja el archivo abierto en exclusiva.
    let script = base.join("c10_bloquea.ps1");
    std::fs::write(
        &script,
        format!(
            "$f = [IO.File]::Open('{}', 'Open', 'Read', 'None')\nStart-Sleep -Seconds 40\n$f.Close()\n",
            bloqueado.display()
        ),
    )
    .unwrap();
    let mut hijo = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script.to_string_lossy(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("no se pudo lanzar el proceso que bloquea el archivo");
    let pid = hijo.id();

    let mut fallos = 0;

    // 1) La aplicacion sabe QUIEN lo tiene abierto.
    let mut detectado = false;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(300));
        if crate::procesos::quien_lo_tiene_abierto(&bloqueado)
            .iter()
            .any(|p| p.pid == pid)
        {
            detectado = true;
            break;
        }
    }
    fallos += comprobar(
        detectado,
        "se detecta el programa que tiene abierto el archivo (Restart Manager)",
    );

    // 2) Movimiento. Aqui hacemos de interfaz: respondemos a la pregunta.
    let mut s = Settings::default();
    s.mode = Mode::Mover;
    s.verify = Verify::Tamano;
    s.conflict = Conflict::Sobrescribir;
    s.force_copy = true;
    s.retries = 0;

    let (plan, shared) = analizar(&origen, &destino, &s);
    let shared2 = Arc::clone(&shared);
    let s2 = s.clone();
    let hilo = std::thread::spawn(move || engine::run_blocking(plan, s2, shared2));

    let mut preguntas = 0;
    let inicio = std::time::Instant::now();
    loop {
        let pendiente = { shared.pregunta.lock().unwrap().is_some() };
        if pendiente {
            preguntas += 1;
            let mut p = shared.pregunta.lock().unwrap();
            if let Some(q) = p.as_mut() {
                q.respuesta = Some(crate::engine::Respuesta::CerrarYReintentar);
            }
            drop(p);
        }
        if hilo.is_finished() || inicio.elapsed().as_secs() > 40 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = hilo.join();
    let _ = hijo.kill();
    let _ = hijo.wait();

    fallos += comprobar(
        preguntas > 0,
        &format!("la aplicacion pregunto que hacer ({} pregunta/s)", preguntas),
    );
    let st = shared.snapshot();
    fallos += comprobar(
        st.failed == 0,
        &format!("el movimiento termino sin errores (failed={})", st.failed),
    );
    fallos += comprobar(
        destino.join("bloqueado.txt").exists(),
        "el archivo que estaba abierto acabo en el destino",
    );
    fallos += comprobar(destino.join("libre.txt").exists(), "y el otro tambien");
    fallos += comprobar(!bloqueado.exists(), "los originales ya no estan en el origen");

    imprimir(fallos);
    fallos
}
// ---------------------------------------------------------------------------
// Utilidades
// ---------------------------------------------------------------------------
fn preparar(origen: &Path) {
    std::fs::create_dir_all(origen.join("sub").join("deep")).unwrap();
    std::fs::write(origen.join("a.txt"), vec![b'A'; 1500]).unwrap();
    std::fs::write(origen.join("sub").join("b.bin"), vec![b'B'; 300 * 1024]).unwrap();
    std::fs::write(origen.join("sub").join("deep").join("c.txt"), b"contenido profundo").unwrap();
    // Este debe quedar fuera por el filtro de extensiones.
    std::fs::write(origen.join("basura.tmp"), b"no me copies").unwrap();
}

fn analizar(origen: &Path, destino: &Path, s: &Settings) -> (plan::Plan, Arc<Shared>) {
    let shared = Shared::new();
    let p = plan::build(&[origen.to_path_buf()], destino, s, "selftest".to_string())
        .expect("el analisis no deberia fallar");
    (p, shared)
}

fn ejecutar(p: plan::Plan, s: Settings, shared: Arc<Shared>) {
    engine::run_blocking(p, s, shared);
}

/// Mapa "ruta relativa -> sha256" de todos los archivos de un arbol.
/// No cuenta los `.tmp`: los filtros por defecto los dejan fuera a proposito.
fn huellas(dir: &Path) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for e in walkdir::WalkDir::new(dir).into_iter().filter_map(|e| e.ok()) {
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(dir)
            .unwrap_or(e.path())
            .to_string_lossy()
            .to_lowercase();
        if rel.contains("rustmovee-parcial") || rel.ends_with(".tmp") {
            continue;
        }
        v.push((rel, sha256(e.path())));
    }
    v.sort();
    v
}

fn sha256(p: &Path) -> String {
    let mut f = std::fs::File::open(p).unwrap();
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).unwrap();
    format!("{:x}", h.finalize())
}

fn hay_temporales(dir: &Path) -> bool {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".rustmovee-parcial")
        })
}

fn comprobar(ok: bool, texto: &str) -> u32 {
    println!("   [{}] {}", if ok { "OK  " } else { "FALLO" }, texto);
    if ok {
        0
    } else {
        1
    }
}

fn imprimir(fallos: u32) {
    if fallos == 0 {
        println!("   -> caso superado");
    } else {
        println!("   -> {} comprobacion(es) fallida(s)", fallos);
    }
}
