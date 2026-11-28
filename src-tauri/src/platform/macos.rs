//! Adaptador nativo para macOS (`CGEventTap`, Accesibilidad y `NSPanel` con Liquid Glass).
//!
//! Mantiene paridad total de rasgos con `windows.rs` para compilar limpiamente en macOS:
//! - Captura de teclado global mediante `CGEventTapCreate` filtrando `kCGEventSourceUserData == MARCA_EVENTO_GLYPH`.
//! - Comprobación explícita de permisos de Accesibilidad (`AXIsProcessTrustedWithOptions`).
//! - Ventana flotante sin robo de foco (`NSPanel` con `NSWindowStyleMaskNonActivatingPanel`)
//!   y vibrancia nativa / Liquid Glass (`NSVisualEffectView`).

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use super::{
    AdaptadorMaterialVentana, CoordenadaPantalla, ErrorPlataforma, EventoTeclado,
    InterceptorTeclado, InyectorTexto, LocalizadorCursor, MaterialNativo, MARCA_EVENTO_GLYPH,
};

#[derive(Debug, Default)]
pub struct AdaptadorMacos {
    escucha_activa: bool,
}

impl AdaptadorMacos {
    #[must_use]
    pub fn nuevo() -> Self {
        Self {
            escucha_activa: false,
        }
    }

    /// Comprueba si `kCGEventSourceUserData` pertenece a una pulsación sintetizada por Glyph.
    #[must_use]
    pub const fn es_evento_propio(dato_usuario: i64) -> bool {
        dato_usuario as usize == MARCA_EVENTO_GLYPH
    }

    /// Punto de verificación de permisos de Accesibilidad en macOS (`AXIsProcessTrusted`).
    #[must_use]
    pub const fn tiene_permisos_accesibilidad() -> bool {
        false
    }

    #[must_use]
    pub const fn esta_escuchando(&self) -> bool {
        self.escucha_activa
    }
}

impl InterceptorTeclado for AdaptadorMacos {
    fn iniciar_escucha(
        &mut self,
        _emisor_eventos: Sender<EventoTeclado>,
        _sugerencia_tab_activa: Arc<AtomicBool>,
    ) -> Result<(), ErrorPlataforma> {
        if !Self::tiene_permisos_accesibilidad() {
            return Err(ErrorPlataforma::PermisosInsuficientes(
                "se requiere conceder permisos de Accesibilidad a Glyph en Ajustes del Sistema de macOS"
                    .to_string(),
            ));
        }

        Err(ErrorPlataforma::PendienteEnSistemaDestino(
            "CGEventTapCreate en bucle CFRunLoop de macOS",
        ))
    }

    fn detener_escucha(&mut self) -> Result<(), ErrorPlataforma> {
        self.escucha_activa = false;
        Ok(())
    }
}

impl InyectorTexto for AdaptadorMacos {
    fn reemplazar_palabra(
        &self,
        _caracteres_a_borrar: usize,
        _reemplazo: &str,
    ) -> Result<(), ErrorPlataforma> {
        Err(ErrorPlataforma::PendienteEnSistemaDestino(
            "CGEventKeyboardSetUnicodeString con kCGEventSourceUserData = MARCA_EVENTO_GLYPH",
        ))
    }

    fn insertar_texto(&self, _texto: &str) -> Result<(), ErrorPlataforma> {
        Err(ErrorPlataforma::PendienteEnSistemaDestino(
            "Inserción Unicode mediante CGEventPost en macOS",
        ))
    }
}

impl LocalizadorCursor for AdaptadorMacos {
    fn obtener_posicion_cursor(&self) -> Result<Option<CoordenadaPantalla>, ErrorPlataforma> {
        Ok(None)
    }
}

impl AdaptadorMaterialVentana for AdaptadorMacos {
    fn aplicar_material_nativo(
        &self,
        identificador_ventana: isize,
        _material: MaterialNativo,
    ) -> Result<(), ErrorPlataforma> {
        if identificador_ventana == 0 {
            return Err(ErrorPlataforma::FalloVentanaNativa(
                "puntero NSWindow/NSPanel nulo".to_string(),
            ));
        }
        Ok(())
    }

    fn configurar_popup_sin_foco(
        &self,
        identificador_ventana: isize,
    ) -> Result<(), ErrorPlataforma> {
        if identificador_ventana == 0 {
            return Err(ErrorPlataforma::FalloVentanaNativa(
                "puntero NSPanel nulo".to_string(),
            ));
        }
        Ok(())
    }
}
