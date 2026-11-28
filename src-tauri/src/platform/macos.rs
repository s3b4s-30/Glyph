//! Adaptador nativo para macOS (`CGEventTap`, permisos de Accesibilidad y `NSPanel` Liquid Glass).
//!
//! Estructura base preparada para compatibilidad multiplataforma desde el inicio.

use super::{
    AdaptadorMaterialVentana, CoordenadaPantalla, ErrorPlataforma, InterceptorTeclado,
    InyectorTexto, LocalizadorCursor, MaterialNativo, MARCA_EVENTO_GLYPH,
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

    /// Comprueba si `eventSourceUserData` pertenece a una pulsación emitida por Glyph.
    #[must_use]
    pub const fn es_evento_propio(dato_usuario: i64) -> bool {
        dato_usuario as usize == MARCA_EVENTO_GLYPH
    }

    #[must_use]
    pub const fn esta_escuchando(&self) -> bool {
        self.escucha_activa
    }
}

impl InterceptorTeclado for AdaptadorMacos {
    fn iniciar_escucha(&mut self) -> Result<(), ErrorPlataforma> {
        Err(ErrorPlataforma::PendienteImplementacion(
            "CGEventTap de macOS y verificación de Accesibilidad (Fase 3)",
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
        Err(ErrorPlataforma::PendienteImplementacion(
            "Inyección CGEvent en macOS (Fase 3)",
        ))
    }

    fn insertar_texto(&self, _texto: &str) -> Result<(), ErrorPlataforma> {
        Err(ErrorPlataforma::PendienteImplementacion(
            "Inserción CGEvent en macOS (Fase 3)",
        ))
    }
}

impl LocalizadorCursor for AdaptadorMacos {
    fn obtener_posicion_cursor(&self) -> Result<Option<CoordenadaPantalla>, ErrorPlataforma> {
        Ok(None)
    }
}

impl AdaptadorMaterialVentana for AdaptadorMacos {
    fn aplicar_material(&self, _material: MaterialNativo) -> Result<(), ErrorPlataforma> {
        Ok(())
    }
}
