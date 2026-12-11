<p align="center">
  <img src="../assets/hero-es.png" alt="PecoFence — Un escritorio más tranquilo. Todo a tu alcance. Tres grupos reales de escritorio con fondo de cristal." width="1280">
</p>

https://github.com/user-attachments/assets/6320cf28-a791-4720-9659-b4575df021a0

<p align="center">
  <strong>Una alternativa gratuita y de código abierto a Stardock Fences para Windows 11.</strong><br>
  Organiza tus archivos en paneles de cristal. Tráelos delante de cualquier aplicación con un atajo.
</p>

<p align="center">
  <a href="#descarga-pecofence"><strong>Descarga PecoFence →</strong></a>
  &nbsp;·&nbsp; <a href="#míralo-en-acción">Míralo en acción</a>
  &nbsp;·&nbsp; <a href="../README.md">Documentación</a>
</p>

<p align="center">
  <a href="../../README.md">English</a>
  &nbsp;·&nbsp; <a href="README.zh-CN.md">简体中文</a>
  &nbsp;·&nbsp; <a href="README.zh-TW.md">繁體中文</a>
  &nbsp;·&nbsp; <a href="README.ja.md">日本語</a>
  &nbsp;·&nbsp; <a href="README.ko.md">한국어</a>
  &nbsp;·&nbsp; <a href="README.de.md">Deutsch</a>
  &nbsp;·&nbsp; <a href="README.fr.md">Français</a>
  &nbsp;·&nbsp; <strong>Español</strong>
  &nbsp;·&nbsp; <a href="README.pt-BR.md">Português (Brasil)</a>
  &nbsp;·&nbsp; <a href="README.ru.md">Русский</a>
</p>

---

## Dale un lugar a cada cosa

Proyectos, capturas de pantalla, cosas para leer más tarde: guárdalas en sus propios grupos,
ordenadas como tú trabajas. PecoFence añade la estructura justa para que tu escritorio vuelva
a ser útil.

| **Agrupa tu trabajo** | **Ten tus carpetas a mano** | **Despeja el espacio** |
| :--- | :--- | :--- |
| Crea un grupo para cada proyecto. Arrástralo, cambia su tamaño y ajústalo en su sitio. | Coloca una carpeta en vivo sobre el escritorio. Navega por sus subcarpetas y ve los cambios al momento. | Haz doble clic en el escritorio para ocultar los grupos. Vuelve a hacer doble clic para recuperarlos. |

## Míralo en acción

### Una ventana. Varios espacios de trabajo.

Mantén juntos los grupos relacionados como pestañas. Pasa de Work a Art con un clic y,
cuando necesites más sitio, arrastra una pestaña fuera para convertirla en su propio grupo.

![Cambio entre Work y Art y separación de una pestaña en un grupo independiente.](../assets/tabs.gif)

### Tu escritorio, a un atajo de distancia.

Pulsa **Ctrl + Alt + Espacio** para traer tus grupos por encima de la aplicación actual.
Toma lo que necesites y pulsa **Esc** para volver.

![La vista rápida muestra los grupos del escritorio sobre una aplicación; Esc devuelve a la aplicación.](../assets/peek.gif)

<sub>Grabado en PecoFence con archivos de demostración y el tema Fluent. Los GIF se repiten automáticamente.</sub>

## Pequeños detalles, mejor día a día

| Experiencia | Qué obtienes |
| :--- | :--- |
| **Menos ordenar** | Reglas por tipo de archivo, extensión, nombre, comodines, destino del acceso directo, hora y tamaño. Los archivos nuevos encuentran su grupo solos. |
| **Cristal a la medida de tu escritorio** | Temas Fluent y Liquid Glass, modos claro y oscuro, colores por grupo, opacidad y tinte de iconos. |
| **Archivos como siempre** | Menús contextuales del Explorador, arrastrar y soltar, copiar y pegar, selección múltiple, miniaturas y vistas de iconos, lista y detalles. |
| **Espacio cuando lo necesitas** | Contrae un grupo hasta su título. Pasa el cursor para expandirlo. Bloquea la distribución que te gusta. |
| **Un camino de vuelta** | Instantáneas de distribución, copias de seguridad diarias, importación y exportación de la configuración e intercambio entre pantallas. |
| **Configuración nativa** | Configuración ya usa controles WinUI 3 nativos alojados por Reactor, con cinco páginas de tareas y trece formularios de condiciones de reglas. Las pruebas headless y un recorrido WinUI sintético, incluido cerrar y volver a abrir, han pasado; esto no demuestra paridad funcional ni aceptación de la versión. La distribución elegida incluye Windows App SDK Runtime 2.5.1 autocontenido, sin instalación aparte, y excluye WebView2 (la comprobación del paquete final está pendiente). El Runtime aumenta el tamaño del paquete y el uso de recursos. No se afirma una mejora de tamaño ni de inicio. |

Las reglas de organización automática dejan los archivos en su ubicación original. Los movimientos
que inicias tú funcionan igual que en el Explorador.

[Explora la lista completa de funciones →](../FEATURES.md)

## Habla tu idioma

**Español · English · 简体中文 · 繁體中文 · 日本語**  
**한국어 · Deutsch · Français · Português (Brasil) · Русский**

Los diez idiomas de la interfaz vienen incluidos y funcionan sin conexión. Tus nombres de archivo y
los nombres que pongas tú se conservan. El selector de idioma y los formularios localizados de la Configuración nativa ya están implementados; aún falta la aceptación visual, de accesibilidad y de todas las combinaciones de idioma/DPI.

## Descarga PecoFence

Esta es la edición mantenida de forma independiente en [Tinnci/PecoFence](https://github.com/Tinnci/PecoFence).
Sus canales de Microsoft Store y winget no están configurados; todavía no se ha publicado ninguna versión.
Consulta las [Releases](https://github.com/Tinnci/PecoFence/releases) o los
[artefactos de CI](https://github.com/Tinnci/PecoFence/actions) de este repositorio para ver las compilaciones disponibles,
o compila desde el código fuente como se indica más abajo.

1. Cuando haya una compilación portátil disponible, descarga `pecofence-<versión>-x64.zip` de las Releases o los artefactos de CI de este repositorio.
2. Extrae el **ZIP completo** en una carpeta y ejecuta `pecofence.exe`.
3. Empieza a organizar. Haz clic derecho en el icono de la bandeja cuando necesites la Configuración
   o quieras salir.

**Windows 11 x64 · ZIP portátil · Sin cuenta · Licencia Apache 2.0**

El primer inicio crea los grupos Programas, Carpetas, Archivos y documentos y Escritorio
en el idioma que elijas. Los iconos del escritorio de Windows se restauran al salir.

<details>
<summary><strong>Requisitos, configuración y algunas notas útiles</strong></summary>

- Diseñado para Windows 11 22H2 y posteriores. La mayor parte de las pruebas nativas se ha hecho
  en 25H2; la matriz completa de versiones anteriores y hardware multipantalla sigue en curso.
- Configuración ya tiene cinco páginas de tareas nativas con Reactor/WinUI 3. Las pruebas headless y
  un recorrido WinUI sintético, incluido cerrar y volver a abrir, han pasado; esto no demuestra paridad
  funcional ni aceptación de la versión. Teclado, UI Automation/Narrador, alto contraste, escalado de
  texto, los diez idiomas a DPI de 100%/150%/200% y un equipo limpio siguen siendo pruebas obligatorias
  de aceptación. Aún hay que inspeccionar el paquete, imports y procesos para confirmar el Runtime
  autocontenido de Windows App SDK y la ausencia de WebView2. Full Windows CI aplica un límite de EXE
  de 14 MiB (14.680.064 bytes); la medición final de la versión está pendiente. No se afirma una mejora
  de inicio ni de memoria.
- Mantén `pecofence-watchdog.exe` junto a la aplicación para recuperar los iconos del escritorio.
- La configuración se guarda en `%APPDATA%\PecoFence\workspace.v2.json`. Inicia con `--portable`
  para guardarla en una carpeta `config` junto al ejecutable.
- El nuevo formato no importa ni migra configuraciones antiguas.
  Los archivos existentes se conservan; crea un espacio de trabajo nuevo o importa un documento compatible.
  Consulta la [guía de actualización](../UPGRADING.md).
- El cristal usa el fondo de pantalla estático. No refracta otras aplicaciones ni fondos
  de vídeo en directo.
- Los cuadros de diálogo propios de Windows y las entradas de terceros en el menú del Explorador
  siguen el idioma de Windows.
- Las versiones portátiles no están firmadas. Si Windows SmartScreen aparece en el primer inicio, elige
  **Más información → Ejecutar de todas formas** solo si confías en la fuente de la compilación.

[Guía de la edición portátil](../PORTABLE.md) · [Guía de idiomas](../LOCALIZATION.md)

</details>

## Constrúyelo. Hazlo tuyo.

PecoFence tiene licencia Apache 2.0 y las contribuciones son bienvenidas: desde una traducción más
precisa hasta una interacción de escritorio mejor resuelta.

[Contribuir](../../CONTRIBUTING.md) · [Mejorar una traducción](../LOCALIZATION.md) · [Guía de desarrollo](../DEVELOPMENT.md)

<details>
<summary><strong>Compilar desde el código fuente</strong></summary>

Instala Rust stable y Visual Studio Build Tools con la carga de trabajo de C++ y el Windows SDK.
El Windows SDK es una herramienta de desarrollo, distinta del runtime de Windows App SDK incluido.
Las compilaciones públicas usan solo este repositorio y registros públicos,
incluido `crates/spm-contracts` (0.2.0); no necesitan un token privado ni una copia
de SPM. El backend opcional `Tinnci/spm` sigue siendo privado y solo se necesita
para datos SPM en vivo, no para compilar o usar los grupos de escritorio normales.
No se distribuye con PecoFence. Consulta el [límite SPM](../SPM_BOUNDARY.md).

```powershell
cargo build --locked --release
```

Crea un ZIP portátil listo para distribuir:

```powershell
./scripts/packaging/make-portable.ps1
```

El espacio de trabajo se organiza en `crates/` para la aplicación Rust, `locales/` para las
traducciones y `scripts/` para verificación y empaquetado. La dirección elegida para Configuración
es WinUI 3 nativo alojado por Reactor, no una interfaz web.
El proyecto de vídeo opcional en `extras/` es independiente de la compilación de la aplicación.

[Instrucciones de publicación](../RELEASING.md) · [Estructura del código](../DEVELOPMENT.md#architecture) · [Puertas de verificación](../VERIFICATION_GATES.md)

</details>

---

**Hecho para un escritorio al que da gusto volver.**  
[Licencia Apache 2.0](../../LICENSE) · [Avisos de terceros](../../third_party/README.md)
