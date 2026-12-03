//! Incrusta en el .exe de Windows el icono y los datos del producto, para que
//! se vea bien en el Explorador, en la barra de tareas y en Propiedades.
//!
//! Si el SDK de Windows no tiene el compilador de recursos (`rc.exe`), el
//! proyecto sigue compilando: simplemente se avisa y el .exe se queda sin icono.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/Rust-Movee.ico");

    #[cfg(windows)]
    {
        let mut recurso = winres::WindowsResource::new();
        recurso.set_icon("assets/icon/Rust-Movee.ico");
        recurso.set("ProductName", "Rust-Movee");
        recurso.set(
            "FileDescription",
            "Rust-Movee - mover archivos entre discos",
        );
        recurso.set("FileVersion", "1.1.1.0");
        recurso.set("ProductVersion", "1.1.1.0");
        recurso.set("LegalCopyright", "MIT");
        recurso.set("OriginalFilename", "RustMovee.exe");
        if let Err(e) = recurso.compile() {
            println!(
                "cargo:warning=No se pudo incrustar el icono en el .exe ({}). \
                 El programa funciona igual, solo se queda con el icono por defecto.",
                e
            );
        }
    }
}
