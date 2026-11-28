//! Capa 2: Adaptadores nativos por sistema operativo.
//!
//! Define los rasgos comunes para captura de teclado, inyección segura de texto,
//! localización del punto de escritura y materiales nativos de ventana sin acoplar
//! la lógica lingüística de `core/`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Identificador hexadecimal ("GLYP") estampado en eventos de teclado sintetizados
/// por Glyph para que el propio hook global los ignore y evite bucles infinitos.
pub const MARCA_EVENTO_GLYPH: usize = 0x474C_5950;

/// Coordenadas físicas en pantalla donde anclar el mini-popup sin foco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoordenadaPantalla {
    pub x: i32,
    pub y: i32,
}

/// Materiales visuales nativos soportados según el sistema operativo anfitrión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaterialNativo {
    Solido,
    Mica,
    Acrylic,
    LiquidGlass,
}

/// Errores explícitos de interacción con las APIs del sistema operativo.
#[derive(Debug, Error)]
pub enum ErrorPlataforma {
    #[error("Permisos del sistema insuficientes: {0}")]
    PermisosInsuficientes(String),

    #[error("Error en el interceptor global de teclado: {0}")]
    FalloHookTeclado(String),

    #[error("No se pudo inyectar el texto en la aplicación activa: {0}")]
    FalloInyeccionTexto(String),

    #[error("Funcionalidad nativa pendiente de activación ({0})")]
    PendienteImplementacion(&'static str),
}

/// Contrato para escuchar pulsaciones globales sin bloquear el hilo del sistema.
pub trait InterceptorTeclado: Send {
    fn iniciar_escucha(&mut self) -> Result<(), ErrorPlataforma>;
    fn detener_escucha(&mut self) -> Result<(), ErrorPlataforma>;
}

/// Contrato para borrar la palabra errónea e insertar el reemplazo o sugerencia `Tab`.
pub trait InyectorTexto: Send + Sync {
    fn reemplazar_palabra(
        &self,
        caracteres_a_borrar: usize,
        reemplazo: &str,
    ) -> Result<(), ErrorPlataforma>;

    fn insertar_texto(&self, texto: &str) -> Result<(), ErrorPlataforma>;
}

/// Contrato para ubicar el cursor de texto activo (*caret*) en pantalla.
pub trait LocalizadorCursor: Send + Sync {
    fn obtener_posicion_cursor(&self) -> Result<Option<CoordenadaPantalla>, ErrorPlataforma>;
}

/// Contrato para aplicar vibrancia/Liquid Glass (macOS) o Mica/Acrylic (Windows).
pub trait AdaptadorMaterialVentana: Send + Sync {
    fn aplicar_material(&self, material: MaterialNativo) -> Result<(), ErrorPlataforma>;
}

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "macos")]
pub mod macos;
