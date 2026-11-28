//! Biblioteca principal de Glyph: une el núcleo puro (`core`), los adaptadores
//! de sistema operativo (`platform`) y el ciclo de vida bajo demanda de Tauri v2.

pub mod core;
pub mod platform;

use thiserror::Error;

/// Errores de nivel superior durante el arranque o ejecución de la aplicación.
#[derive(Debug, Error)]
pub enum ErrorAplicacion {
    #[error("Error en el entorno de ejecución de Tauri: {0}")]
    Tauri(#[from] tauri::Error),
}

/// Inicia el proceso residente de Glyph sin abrir ventanas pesadas al arrancar.
pub fn ejecutar() -> Result<(), ErrorAplicacion> {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .map_err(ErrorAplicacion::from)
}
