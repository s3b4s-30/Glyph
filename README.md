# Glyph

**Glyph** es un autocorrector y predictor de escritorio ultraligero, **100 % offline** y no invasivo para **Windows** (diseñado desde su base para **macOS**), desarrollado bajo **Elytras** con licencia abierta **MIT**.

Opera íntegramente en local mediante algoritmos léxicos deterministas en Rust (**SymSpell** + geometría física de teclado **QWERTY** + **bigramas** en **SQLite**), sin llamadas de red, sin telemetría y sin depender de APIs de IA en la nube.

---

## Flujo de escritura no invasivo

Glyph interviene únicamente cuando aporta certeza y nunca roba el foco de la aplicación activa:

| Acción / Atajo | Comportamiento exacto |
| :--- | :--- |
| **`Espacio` y puntuación (`,`, `.`, `?`, `!`, `;`, `:`)** | **Autocorrección directa de alta confianza:** solo reemplaza la palabra cuando existe una **única candidata clara** por cercanía física en QWERTY, transposición, tilde faltante o doble mayúscula accidental (`cancion` → `canción`, `hpla` → `hola`, `HOla` → `Hola`). Si la palabra ya es válida, es jerga cotidiana, código técnico (`camelCase`, `snake_case`, unidades `100ms`, extensiones `.rs`, URLs) o hay **ambigüedad** entre opciones válidas (`caxa` entre `casa` y `caza`, `buevos` entre `huevos`/`nuevos`), **no modifica el texto**. |
| **`Tab`** | **Mini-popup de una sola sugerencia:** muestra una ventana flotante sin foco (`focusable: false`) anclada al cursor de texto (*caret*) con **exclusivamente la mejor sugerencia** (completado de la palabra en curso o predicción por bigramas tras un espacio, permaneciendo silencioso en preposiciones y artículos cortos). Presionar `Tab` la inserta; si no hay sugerencia visible, `Tab` mantiene su comportamiento normal en cualquier editor, navegador o terminal. |
| **`Esc` o seguir escribiendo** | Oculta y descarta de inmediato la sugerencia activa sin interrumpir la escritura. |
| **`Backspace` / `Delete` o `Ctrl+Z` / `Cmd+Z`** | **Aprendizaje adaptativo al deshacer (total o parcial):** si Glyph corrige una palabra y deshaces o borras letras justo después para escribir otra opción, inhibe esa corrección automática y registra el par **`(palabra_escrita → palabra_elegida_final)`** (o incorpora tu término original al diccionario personal) sin contaminar los bigramas previos. |

---

## Arquitectura en tres capas

El código mantiene una separación estricta de responsabilidades para garantizar velocidad en microsegundos, bajo consumo de memoria y portabilidad entre sistemas operativos:

```text
Glyph/
├── src/                        # Capa 3 (Frontend bajo demanda): React + TypeScript estricto
│   ├── components/             # MiniPopupSugerencia (1 opción Tab) y PanelAjustes
│   ├── services/               # Puente tipado IPC y eventos Tauri v2
│   └── themes/                 # Presets y variables dinámicas de apariencia
└── src-tauri/
    └── src/
        ├── core/               # Capa 1 (Núcleo 100 % puro en Rust, sin UI ni APIs del SO)
        │   ├── qwerty.rs       # Coordenadas físicas escalonadas QWERTY, tildes y ñ
        │   ├── symspell.rs     # Índice de borrados simétricos sobre prefijos compactos
        │   ├── decision.rs     # Reglas deterministas para Espacio, Tab y anti-ambigüedad
        │   ├── almacen_sqlite.rs # SQLite embebido (WAL) e importación/exportación
        │   └── aprendizaje.rs  # Máquina de estados poscorrección y bigramas
        ├── platform/           # Capa 2 (Adaptadores nativos por sistema operativo)
        │   ├── mod.rs          # Rasgos comunes sin bloqueos (AtomicBool + mpsc)
        │   ├── flujo.rs        # Coordinador de búfer de escritura e inyección segura
        │   ├── windows.rs      # WH_KEYBOARD_LL en hilo propio, SendInput, Caret y Mica/Acrylic
        │   └── macos.rs        # Contratos para CGEventTap, Accesibilidad y NSPanel Liquid Glass
        └── lib.rs / ventanas.rs # Capa 3 (Orquestación Tauri): Bandeja del sistema y ciclo de vida
```

### Consumo mínimo, instancia única y ventanas bajo demanda
- El motor en Rust reside en la **bandeja del sistema (*system tray*)** sin abrir procesos WebView al arrancar (`"windows": []`), con **guardia nativa de instancia única** para impedir procesos duplicados (un segundo arranque enfoca o abre directamente los ajustes de la instancia activa).
- La ventana de **Configuración, Diccionario y Temas** se instancia bajo demanda al abrirla desde la bandeja y **se destruye por completo al cerrarla**, liberando de inmediato la memoria del WebView mientras el motor continúa activo en segundo plano.

---

## Personalización, materiales nativos y portabilidad

- **Apariencia configurable:** selección de tema, color de acento, opacidad, desenfoque (*blur*), redondeo de bordes, tipografía, tamaño de fuente y visibilidad del indicador `Tab`, con vista previa en tiempo real.
- **Materiales nativos por sistema operativo:** soporte para **Mica**, **Acrylic** o modo sólido en Windows 11, y arquitectura preparada para **Liquid Glass / vibrancia nativa (`NSPanel` + `NSVisualEffectView`)** en macOS.
- **Privacidad y portabilidad offline:** todos los reemplazos aprendidos, frecuencias y bigramas viven localmente en SQLite y pueden exportarse o importarse en formato **`.json`** (incluyendo carga de archivos semilla iniciales) o como instantánea atómica **`.sqlite`** para llevar tu aprendizaje entre equipos sin conexión a internet.

---

## Requisitos y compilación desde el código fuente

### Requisitos previos
- **Rust** (`1.85+`, edición 2021) y **Cargo**
- **Node.js** (`20+`) y **npm**
- En Windows: **Microsoft C++ Build Tools** y **WebView2 Runtime**

### Comandos principales

```bash
# 1. Instalar dependencias del frontend
npm install

# 2. Ejecutar en modo desarrollo (bandeja del sistema + recarga en caliente)
npm run tauri dev

# 3. Ejecutar pruebas unitarias e integrales del motor en Rust
cargo test --manifest-path src-tauri/Cargo.toml

# 4. Verificar análisis estático estricto (Rust y TypeScript)
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run typecheck

# 5. Generar binario optimizado de producción
npm run tauri build
```

---

## Licencia

Distribuido bajo la licencia **MIT**. Consulta el archivo [LICENSE](./LICENSE) para más detalles.
