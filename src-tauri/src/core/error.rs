//! Errores tipados del núcleo lingüístico y de persistencia (`core/`).

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ErrorNucleo {
    #[error("Configuración inválida: {0}")]
    ConfiguracionInvalida(&'static str),

    #[error("Error en la base de datos local SQLite: {0}")]
    BaseDatos(#[from] rusqlite::Error),

    #[error("Error al procesar paquete de conocimiento JSON: {0}")]
    SerializacionJson(#[from] serde_json::Error),

    #[error("Error de lectura o escritura de archivo local: {0}")]
    EntradaSalida(#[from] std::io::Error),

    #[error("Paquete de portabilidad incompatible o inválido: {0}")]
    FormatoPortabilidadInvalido(String),
}
