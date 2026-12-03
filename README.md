<div align="center">

<img src="assets/logo/logo.png" alt="Rust-Movee" width="140">

# Rust-Movee

**Mueve archivos de un disco a otro sin comandos, sin sustos y sin perder la ruta original.**

<p>
  <a href="https://github.com/carlosia6/Rust-Movee/releases/latest">
    <img src="https://img.shields.io/badge/Descargar-RustMovee.exe-2f74c0?style=for-the-badge&logo=windows&logoColor=white" alt="Descargar">
  </a>
  <a href="#cómo-se-usa">
    <img src="https://img.shields.io/badge/Cómo%20se%20usa-3%20pasos-3b82f6?style=for-the-badge" alt="Cómo se usa">
  </a>
</p>

Un solo `.exe`. Nada que instalar: ni .NET, ni WebView, ni Java.

![versión](https://img.shields.io/badge/versi%C3%B3n-1.2.0-3b82f6)
![plataforma](https://img.shields.io/badge/Windows-10%20%7C%2011%20(x64)-2f74c0)
![licencia](https://img.shields.io/badge/licencia-MIT-22c55e)
![rust](https://img.shields.io/badge/Rust-1.99-dea584)

[Características](#características) ·
[Cómo se usa](#cómo-se-usa) ·
[Ajustes](#los-ajustes-explicados) ·
[Descargar](#descargar) ·
[Compilar](#compilar-desde-el-código) ·
[Problemas](#problemas-conocidos)

<img src="docs/captura.png" alt="Rust-Movee en Windows" width="860">

</div>

---

## Características

- **Mueve o copia** archivos y carpetas completas de un disco a otro (C:, D:, un pendrive, una carpeta de red...).
- **Origen y destino con el explorador de Windows** (diálogos nativos). También puedes **arrastrar
  carpetas y archivos** desde el Explorador y soltarlos sobre la ventana.
- **Analiza antes de tocar nada**: cuántos archivos, cuánto ocupan, qué nombres chocan, cuánto
  espacio queda en el destino y si cabe todo.
- **Verifica las copias** (tamaño o SHA-256) antes de borrar el original.
- **Deja la ruta original funcionando**: al mover, puede crear un enlace de Windows para que la
  carpeta antigua siga abriéndose igual aunque los datos vivan ya en el otro disco.
- **Recrea los enlaces que había dentro** de la carpeta (por ejemplo el `storage:link` de Laravel),
  reubicándolos al disco nuevo.
- **Progreso en vivo**: barra, archivos hechos, velocidad, tiempo restante y registro de todo.
- **Pausar / Reanudar / Cancelar** en cualquier momento, sin dejar archivos a medias.
- **Se limpia sola**: al terminar bien, la carpeta movida desaparece de la lista de origen, y hay un
  botón para **volver atrás** si algo no salió como esperabas.
- **Si un archivo está abierto en otro programa**, te dice **cuál** es y te ofrece cerrarlo para
  continuar (o saltarlo, o cancelar).
- **Simulación**: ver exactamente qué haría, sin modificar ni un byte.
- **Más de 30 ajustes**: filtros, conflictos, papelera, límite de velocidad, reintentos, registro...

---

## Cómo se usa

**1. Origen** — pulsa `Añadir carpeta...` y elige de dónde salen los archivos. Puedes añadir varias
carpetas y archivos sueltos; cada uno aparece con su letra de disco y la `x` lo quita. También puedes
arrastrarlos desde el Explorador.

**2. Destino** — pulsa `Elegir carpeta destino...`. Debajo verás el **espacio libre del disco de
destino** y un aviso: verde = mismo disco (mover es instantáneo), naranja = discos distintos (se
copia, se verifica y después se borra el original).

**3. Revisar y lanzar** — pulsa `Analizar`: aparece la tabla de archivos con su tamaño, su decisión y
su estado, los choques de nombres y los avisos. Cuando todo te cuadre, pulsa **INICIAR**.

> **La botonera queda fija abajo.** `Analizar`, `INICIAR`, `Volver atrás` y `Abrir la carpeta de
> destino` están siempre a la vista en la parte inferior del panel; el desplazamiento solo mueve los
> ajustes de arriba (hasta *Ajustes avanzados*).

> ¿Primera vez? Activa **SIMULACIÓN** en *Ajustes avanzados* y pulsa Analizar: te dirá exactamente
> qué haría, sin tocar nada.

### Al terminar: la lista y «Volver atrás»

- Si el movimiento termina **bien** (sin errores ni avisos), la carpeta que acabas de mover se
  **quita sola de la lista**, como si pulsaras su `x`.
- Si hubo **cualquier error o aviso**, la carpeta **se queda** en la lista por si quieres
  reintentar, y aparece el botón **Volver atrás**.
- **Volver atrás** deshace el último movimiento: devuelve al origen los archivos que sí se movieron
  (comprobándolos otra vez) y después quita del destino las carpetas que se crearon, dejando el
  destino como estaba. Antes de hacerlo te dice cuántos archivos va a devolver y qué carpetas va a
  quitar.
- Si el movimiento dejó la ruta original **como enlace**, primero se quita el enlace (solo si apunta
  a ese destino) y después se devuelven los archivos. Si aun así no se puede, sale una ventana
  explicando el motivo.

> Ejemplo: movías `C:\xampp\htdocs\proyecto` a `D:\proyectos` y a mitad falló un archivo por
> permisos. La carpeta sigue en la lista, y con **Volver atrás** los archivos que ya estaban en D:
> vuelven a `C:\xampp\htdocs\proyecto` y la carpeta nueva de `D:\proyectos` desaparece.

> **Permisos de administrador.** Al abrirla, si no tienes permisos la app te lo pregunta con una
> ventana y un botón (**Reiniciar como administrador**): Windows muestra su aviso de siempre y la
> aplicación se abre ya con permisos. Solo hace falta para carpetas que Windows protege (Program
> Files, la carpeta de Windows, `htdocs` de XAMPP, carpetas de otro usuario...): sin permisos la
> copia **sí llega** al destino, pero Windows responde «Acceso denegado» al borrar el original.
> Si dices que no, la app funciona igual para todo lo demás y el botón queda siempre en la barra
> superior por si cambias de idea.

---

## Los ajustes, explicados

### Ajustes rápidos (barra superior)

| Botón | Qué configura |
|---|---|
| **Rápido** | Mover sin verificar y sobrescribiendo. Lo más veloz, lo menos seguro. |
| **Seguro** | Mover verificando SHA-256, preguntando ante choques, reintentos y limpieza de carpetas vacías. **Recomendado.** |
| **Respaldo** | Copiar (sin borrar el origen) verificando SHA-256 y renombrando si hay choques. |
| **Sincronizar** | Copiar verificando tamaño, omitiendo lo que ya existe y borrando carpetas vacías del origen. |

### Mover o copiar

- **Mover**: los archivos pasan al destino y se borran del origen.
  - *Mismo disco*: es un simple renombrado, **instantáneo** (no se copian datos).
  - *Discos distintos*: se copia → se verifica → se borra el original.
- **Copiar**: se crea la copia y el original **no se toca**.

### Dejar la ruta original funcionando (enlace al disco nuevo)

Pensado para juegos, programas o carpetas grandes que quieres llevar a otro disco **sin que nada se
entere**. Al activar esta casilla (solo aparece activa en modo *Mover*):

```text
Antes:   C:\Juegos\MiJuego        (los datos, ocupando 60 GB en C:)
Después: C:\Juegos\MiJuego  --->  D:\Juegos\MiJuego   (enlace de Windows)
         D:\Juegos\MiJuego        (los datos, ahora en D:)
```

En la ruta original queda un **enlace de directorio** (un *junction* de NTFS): se abre exactamente
igual que la carpeta de antes, los accesos directos siguen funcionando y los programas siguen
encontrando sus archivos, pero los datos ya no ocupan espacio en el disco original.

Detalles que conviene saber:

- **No necesita permisos de administrador** (a diferencia de los enlaces simbólicos).
- La app **crea la carpeta del origen dentro del destino** (una subcarpeta con su mismo nombre)
  para que el enlace tenga un destino propio y limpio.
- El enlace **solo se crea si todos los archivos de esa carpeta se movieron**. Si algo falló o un
  filtro dejó archivos atrás, la app **no** crea el enlace y te lo explica: así nunca esconde datos.
- El disco de la ruta original debe ser **NTFS** (no exFAT ni FAT32) y el destino una carpeta
  **local** (no de red). La app lo comprueba en el análisis y te avisa antes de empezar.
- Al terminar, el enlace se **verifica leyendo su destino** y se anota en el registro.
- Para deshacerlo: borra la carpeta enlazada (se borra solo el enlace, no los datos) y vuelve a
  mover los archivos a su sitio.

#### Enlaces que ya había dentro de la carpeta (Laravel, `storage:link`, etc.)

Si dentro de la carpeta de origen hay enlaces (junctions o enlaces simbólicos), la app **no los
atraviesa** —así no duplica datos ni entra en bucles— pero **tampoco los deja atrás**: los
**recrea en el destino** y los **reubica** si apuntaban a algo que también se movió.

```text
backend\storage\app\public\...                            <- los datos reales
backend\public\storage  ->  backend\storage\app\public    <- enlace (storage:link)

tras mover C:\xampp\htdocs\fecamponor a D:\proyectos:

D:\proyectos\fecamponor\backend\public\storage
    ->  D:\proyectos\fecamponor\backend\storage\app\public      (recreado y reubicado)

C:\xampp\htdocs\fecamponor
    ->  D:\proyectos\fecamponor                                  (enlace de la ruta original)
```

Y el archivo se sigue leyendo por la ruta antigua, encadenando los dos enlaces.

### Verificación

| Opción | Qué comprueba | Cuándo usarla |
|---|---|---|
| Sin verificar | nada | Cuando la velocidad es lo único que importa. |
| Verificar tamaño | que la copia ocupa lo mismo | Buen equilibrio; detecta copias truncadas. |
| Verificar SHA-256 | huella digital del original y de la copia | **Al mover entre discos distintos.** Es lo único que detecta datos corruptos. |

Cuando se verifica, la comparación ocurre **antes** de borrar el original. Si no coincide, el original
se queda donde estaba y el archivo se marca con error.

### Choques (el archivo ya existe en el destino)

- **Preguntar**: el análisis marca los choques y tú decides archivo por archivo, o aplicas la misma
  decisión a todos con un solo botón.
- **Sobrescribir**: se reemplaza el del destino.
- **Omitir**: no se toca el destino (y el original tampoco se borra).
- **Renombrar**: la copia se guarda como `foto (1).jpg`, `foto (2).jpg`... No se pierde nada.

### Filtros

- **Solo extensiones** (`jpg,png,mp4`): lo que no esté, no entra. Vacío = todas.
- **Excluir extensiones** (`tmp,part`): por defecto se ignoran los temporales.
- **Excluir nombres** (`*.tmp,desktop.ini,cache*`): comodines `*` (cualquier cosa) y `?` (un carácter).
- **Tamaño mínimo / máximo** en MB (0 = sin límite).
- **Saltar ocultos / de sistema**.
- **Entrar en subcarpetas** y **profundidad máxima** (0 = todas).

### Estructura y borrado

- **Crear la carpeta de origen dentro del destino**: desactivado se copia el *contenido*; activado se
  crea una carpeta con el nombre del origen.
- **Meter todo dentro de**: crea una subcarpeta con ese nombre en el destino y ahí va todo.
- **Aplanar**: no recrea las subcarpetas; todo acaba en la misma carpeta (los nombres repetidos se
  resuelven según la política de choques).
- **Conservar fecha y hora originales**.
- **Quitar del origen las carpetas que queden vacías** (al mover).
- **Borrar el original a la Papelera de reciclaje**: más seguro, algo más lento, y desactiva el
  movimiento instantáneo dentro del mismo disco.
- **Forzar copiar+borrar aunque sea el mismo disco**: útil para probar el camino lento.

### Rendimiento y errores

- **Trozo de lectura** (4 KB – 64 MB): bloque de copia. 4 MB va bien en casi todo.
- **Límite de velocidad** (MB/s, 0 = sin límite): para no saturar un USB o la red.
- **Reintentos por archivo** y **espera entre reintentos**: con discos externos que se desconectan
  un momento, un reintento salva la operación.

### Seguridad y registro

- **SIMULACIÓN**: analiza y muestra el plan, sin modificar nada.
- **Guardar un registro en un archivo**: historial completo con fecha y hora de cada archivo.
- **Analizar automáticamente al cambiar algo**: mantiene el análisis al día.

---

## Por qué es seguro

Estas son las reglas que sigue el motor (y que se comprueban en las pruebas automáticas):

1. **Nada se escribe directamente sobre el archivo final.** Cada archivo se copia primero a un
   temporal (`.rustmovee-parcial-...`) en la carpeta de destino, y solo cuando la copia está
   completa y verificada se le pone el nombre definitivo.
   → *Cancelar o fallar a medias nunca deja un archivo incompleto en el destino.*
2. **El original solo se borra después** de que la copia esté en su sitio y verificada.
   → *Si algo falla, el archivo sigue estando en el origen.*
3. **Nunca sobrescribe sin decirlo**: los choques se detectan en el análisis, antes de empezar.
4. **Se niega a trabajar mal**: si el destino está dentro del origen (se copiaría a sí mismo) o si no
   cabe, lo dice y no empieza.
5. **Al mover en el mismo disco no copia datos**: solo los reubica (instantáneo y sin riesgo).

---

## Descargar

**[RustMovee.exe](https://github.com/carlosia6/Rust-Movee/releases/latest)** (~15 MB, un solo archivo).

No instala nada, no escribe en el registro y no necesita .NET, WebView2 ni Java. Si Windows SmartScreen
avisa al abrirlo (pasa con cualquier `.exe` sin firma de pago), pulsa *Más información → Ejecutar de
todas formas*.

---

## Compilar desde el código

Requisitos: [Rust](https://rustup.rs) (probado con 1.99, toolchain MSVC) y las *Visual Studio Build
Tools* con el SDK de Windows (enlazador y `rc.exe` para el icono).

```powershell
# Opción rápida: script incluido (compila y deja el .exe en dist\)
.\build.ps1

# O a mano
$env:CARGO_TARGET_DIR = "$PWD\.cargo-target"
cargo build --release
copy .cargo-target\release\RustMovee.exe dist\RustMovee.exe
```

### Pruebas automáticas

```powershell
cargo test                          # 21 pruebas unitarias (formato, rutas, filtros, enlaces, textos, procesos)
.\dist\RustMovee.exe --self-test    # 10 casos de extremo a extremo sobre archivos de verdad
```

`--self-test` crea archivos temporales, los mueve de verdad y comprueba: mover entre discos con
SHA-256, copiar con choque de nombres, simulación, cancelación a mitad (sin restos ni pérdida del
original), la protección contra destino dentro del origen, el **enlace de la ruta original** (se lee y
se escribe a través de él), los **enlaces que había dentro** de una carpeta tipo Laravel y la
**vuelta atrás** (devuelve los archivos al origen y borra la carpeta creada en el destino, incluso
si la ruta original había quedado como enlace).

Las pruebas de enlaces comparan además el bloque que escribe la app con el que escribe el propio
Windows (`mklink /J`), byte a byte.

---

## Problemas conocidos

| Síntoma | Causa y solución |
|---|---|
| La ventana se cierra sola al abrir | Se usa OpenGL por defecto justamente para evitarlo. Si aun así falla, prueba `$env:RUST_MOVEE_RENDERER="wgpu"` antes de ejecutarlo (o al contrario, si ya lo tenías puesto). |
| «Error: ... igvk64.dll» en el registro de Windows | Fallo conocido del controlador Vulkan de algunas gráficas Intel. La app ya usa OpenGL, así que no le afecta. |
| Un archivo se marca con error «no se pudo borrar el original» | El archivo **ya está en el destino**; lo único que falló fue borrarlo del origen (suele ser un archivo en uso, o una carpeta protegida). Ciérralo y bórralo a mano, o usa **Reiniciar como administrador**. |
| «Acceso denegado» al mover desde `C:\xampp`, `Program Files`, etc. | Esos sitios necesitan permisos de administrador. Pulsa **Reiniciar como administrador** en la barra superior (o «Sí» en la ventana que sale al abrir la app). |
| Un archivo no se mueve porque **está abierto** en otro programa | La app te dice **qué programa** lo tiene abierto (el mismo aviso que usa Windows) y te ofrece **Cerrar y continuar** (le pide que se cierre y, si no responde en unos segundos, lo fuerza), **Saltar ese archivo** o **Cancelar la operación**. |
| Rutas muy largas (más de 260 caracteres) | Limitación de Windows. Acorta los nombres de las carpetas intermedias. |
| Un disco externo se desconecta a mitad | Sube los **reintentos** en *Ajustes avanzados*. |
| Quiero recuperar algo que se borró | Activa **Borrar el original a la Papelera** antes de mover, o busca en la Papelera de reciclaje. |

---

## Dónde guarda las cosas

- **Configuración**: `%APPDATA%\RustMovee\config.json` (borra ese archivo para volver a los valores de fábrica).
- **Registro** (si lo activas): donde tú elijas; por defecto `%APPDATA%\RustMovee\rust-movee.log`.
- **Si algo va mal**: `%APPDATA%\RustMovee\ultimo-error.txt`.
- La app **no envía nada a internet** y no toca archivos que no estén en tu selección.

---

## Cómo está hecho

```text
src/
  main.rs      Arranque, icono de la ventana, modo --self-test, gancho de errores
  app.rs       Interfaz gráfica completa (egui/eframe), en español
  config.rs    Ajustes, presets y guardado en JSON
  plan.rs      Análisis: escaneo, filtros, choques, enlaces, plan
  engine.rs    Motor: copiar/mover/verificar, progreso, pausa y cancelación
  disk.rs      Discos: letras, etiquetas, tipo, espacio libre
  link.rs      Enlaces de directorio (junctions) de Windows, sin dependencias externas
  elevate.rs   Permisos de administrador (detectar y pedir)
  format.rs    Números, tamaños y tiempos en español
  selftest.rs  Pruebas de extremo a extremo
```

Dependencias principales: `eframe`/`egui` (interfaz), `rfd` (diálogos nativos de Windows),
`walkdir` (recorrer carpetas), `sha2` (verificación), `sysinfo` (discos), `trash` (Papelera),
`serde`/`serde_json` (configuración), `chrono` (fechas), `open` (abrir la carpeta de destino),
`image` (icono de la ventana).

El motor corre en su propio hilo y se comunica con la interfaz por estado compartido, así que la
ventana nunca se congela mientras copia.

---

<div align="center">
<sub>Hecho con Rust. Licencia MIT.</sub>
</div>
