//! Capa 2: Adaptadores nativos por sistema operativo (`platform/`).
//!
//! Define los contratos comunes para captura global de teclado sin bloqueos,
//! inyección atómica de texto marcada contra bucles infinitos, localización del
//! cursor de escritura y configuración nativa de ventanas (Mica/Acrylic en Windows
//! y `NSPanel` con Liquid Glass/vibrancia en macOS).

pub mod flujo;

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Firma hexadecimal (`"GLYP"`) estampada en `dwExtraInfo` (Windows) y en
/// `kCGEventSourceUserData` (macOS) al inyectar pulsaciones desde Glyph para
/// que el hook global las descarte en nanosegundos y jamás entre en bucle infinito.
pub const MARCA_EVENTO_GLYPH: usize = 0x474C_5950;

/// Fuente desde la cual se obtuvo la posición del punto de escritura en pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrigenCoordenada {
    /// Posición exacta del cursor de edición (*caret*) vía Win32 (`GetGUIThreadInfo`).
    CaretNativo,
    /// Posición del *caret* o control de edición vía Accesibilidad / UI Automation.
    AccesibilidadTexto,
    /// Último *caret* válido de la ventana enfocada o anclaje interno a la ventana activa (jamás el ratón).
    AnclajeVentanaActiva,
}

/// Coordenadas físicas en pantalla donde anclar el mini-popup sin foco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoordenadaPantalla {
    pub x: i32,
    pub y: i32,
    pub origen: OrigenCoordenada,
}

/// Materiales visuales nativos soportados según el sistema operativo anfitrión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaterialNativo {
    Solido,
    Mica,
    Acrylic,
    LiquidGlass,
}

/// Eventos semánticos ligeros enviados desde el hilo del hook global hacia el procesador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventoTeclado {
    /// Carácter alfabético o guion escrito por el usuario.
    Caracter(char),
    /// Barra espaciadora (disparador principal de autocorrección y predicción siguiente).
    Espacio,
    /// Signo de puntuación que cierra una palabra sin requerir autocorrección con espacio.
    DelimitadorPuntuacion(char),
    /// Tecla `Backspace`.
    Retroceso,
    /// Tecla `Delete` / `Suprimir`.
    Suprimir,
    /// Atajo `Ctrl+Z` (Windows) o `Cmd+Z` (macOS).
    DeshacerAtajo,
    /// Tecla `Tab` interceptada y consumida porque existía una sugerencia activa visible.
    AceptarSugerenciaTab,
    /// Tecla `Esc` presionada mientras el mini-popup estaba activo.
    CancelarPopupEsc,
    /// Navegación (`Flechas`, `Inicio`, `Fin`, `Enter`) o atajos de sistema que rompen la palabra en curso.
    CambioContexto,
}

/// Errores explícitos de interacción con las APIs del sistema operativo.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErrorPlataforma {
    #[error("Permisos del sistema insuficientes: {0}")]
    PermisosInsuficientes(String),

    #[error("Error en el interceptor global de teclado: {0}")]
    FalloHookTeclado(String),

    #[error("No se pudo inyectar el texto en la aplicación activa: {0}")]
    FalloInyeccionTexto(String),

    #[error("Error al configurar ventana nativa: {0}")]
    FalloVentanaNativa(String),

    #[error("Funcionalidad nativa pendiente de compilación en este sistema ({0})")]
    PendienteEnSistemaDestino(&'static str),
}

/// Contrato para capturar teclado global sin bloquear el callback del sistema operativo.
pub trait InterceptorTeclado: Send {
    fn iniciar_escucha(
        &mut self,
        emisor_eventos: Sender<EventoTeclado>,
        sugerencia_tab_activa: Arc<AtomicBool>,
    ) -> Result<(), ErrorPlataforma>;

    fn detener_escucha(&mut self) -> Result<(), ErrorPlataforma>;
}

/// Contrato para borrar la palabra original e inyectar el reemplazo o sugerencia `Tab`.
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

/// Contrato para aplicar materiales nativos y estilo sin foco sobre ventanas del sistema.
pub trait AdaptadorMaterialVentana: Send + Sync {
    fn aplicar_material_nativo(
        &self,
        identificador_ventana: isize,
        material: MaterialNativo,
    ) -> Result<(), ErrorPlataforma>;

    fn configurar_popup_sin_foco(&self, identificador_ventana: isize)
        -> Result<(), ErrorPlataforma>;
}

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "macos")]
pub mod macos;

pub use flujo::{ActualizacionPopup, ProcesadorFlujoTeclado};
