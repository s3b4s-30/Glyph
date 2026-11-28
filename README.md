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
**Fase 3 completada** (Adaptadores de sistema operativo en `platform/` con captura global de teclado sin bloqueos, inyección atómica segura contra bucles, ubicación de cursor y soporte Mica/Acrylic). Próximo hito: **Fase 4** (bandeja del sistema, mini-popup `Tab` sin foco y ventana de ajustes bajo demanda).
