# Glyph

Autocorrector de escritorio ultraligero, 100 % offline y no invasivo para Windows y macOS, con sugerencia única aceptable mediante `Tab` y aprendizaje adaptativo local.

## Principios principales
- **Motor offline sin latencia:** Ejecuta localmente en Rust con un consumo mínimo de memoria.
- **Flujo no invasivo:** Corrige automáticamente errores de alta confianza al presionar `Espacio` y muestra una única sugerencia en un mini-popup discreto aceptable con `Tab`.
- **Memoria adaptativa local:** Aprende pares de reemplazo, frecuencias de palabras y bigramas en SQLite, con exportación e importación portátil.
- **Apariencia personalizable:** Compatible con materiales nativos de ventana (vibrancia/Liquid Glass en macOS; Mica/Acrylic o modo sólido en Windows) y temas configurables.

## Arquitectura en tres capas
- **`src-tauri/src/core/`:** Núcleo 100 % multiplataforma en Rust puro (geometría de teclado QWERTY, búsqueda aproximada, motor de decisión para `Espacio` y `Tab`, bigramas y persistencia SQLite).
- **`src-tauri/src/platform/`:** Adaptadores nativos por sistema operativo (`windows.rs` y `macos.rs`) desacoplados mediante rasgos comunes.
- **`src/` y `src-tauri/src/main.rs`:** Interfaz bajo demanda en React + TypeScript, bandeja del sistema y sistema de temas (`src/themes/`).

## Estado
**Fase 4 completada** (Bandeja del sistema, motor activo en segundo plano, mini-popup `Tab` de una sola sugerencia sin foco, ventana de ajustes y diccionario bajo demanda, temas con materiales nativos e importación/exportación offline). Próximo hito: **Fase 5** (perfilado final de RAM/latencia, pulido de casos borde y empaquetado de lanzamiento).
