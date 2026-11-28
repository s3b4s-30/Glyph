//! Errores tipados del núcleo lingüístico puro (`core/`).

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErrorNucleo {
    #[error("Configuración de decisión inválida: {0}")]
    ConfiguracionInvalida(&'static str),
}
