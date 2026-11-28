//! Adaptador nativo para Windows (Win32 `WH_KEYBOARD_LL`, `SendInput`, Mica/Acrylic).
//!
//! Estructura base preparada para la Fase 3.

use super::{
    AdaptadorMaterialVentana, CoordenadaPantalla, ErrorPlataforma, InterceptorTeclado,
    InyectorTexto, LocalizadorCursor, MaterialNativo, MARCA_EVENTO_GLYPH,
};

#[derive(Debug, Default)]
pub struct AdaptadorWindows {
    escucha_activa: bool,
}

impl AdaptadorWindows {
    #[must_use]
    pub fn nuevo() -> Self {
        Self {
            escucha_activa: false,
        }
    }

    /// Comprueba si el metadato `dwExtraInfo` corresponde a una pulsación generada por Glyph.
    #[must_use]
    pub const fn es_evento_propio(info_extra: usize) -> bool {
        info_extra == MARCA_EVENTO_GLYPH
    }

    #[must_use]
    pub const fn esta_escuchando(&self) -> bool {
        self.escucha_activa
    }
}

impl InterceptorTeclado for AdaptadorWindows {
    fn iniciar_escucha(&mut self) -> Result<(), ErrorPlataforma> {
        Err(ErrorPlataforma::PendienteImplementacion(
            "Hook Win32 WH_KEYBOARD_LL (Fase 3)",
        ))
    }

    fn detener_escucha(&mut self) -> Result<(), ErrorPlataforma> {
        self.escucha_activa = false;
        Ok(())
    }
}

impl InyectorTexto for AdaptadorWindows {
    fn reemplazar_palabra(
        &self,
        _caracteres_a_borrar: usize,
        _reemplazo: &str,
    ) -> Result<(), ErrorPlataforma> {
        Err(ErrorPlataforma::PendienteImplementacion(
            "Inyección Win32 SendInput (Fase 3)",
        ))
    }

    fn insertar_texto(&self, _texto: &str) -> Result<(), ErrorPlataforma> {
        Err(ErrorPlataforma::PendienteImplementacion(
            "Inserción Win32 SendInput (Fase 3)",
        ))
    }
}

impl LocalizadorCursor for AdaptadorWindows {
    fn obtener_posicion_cursor(&self) -> Result<Option<CoordenadaPantalla>, ErrorPlataforma> {
        Ok(None)
    }
}

impl AdaptadorMaterialVentana for AdaptadorWindows {
    fn aplicar_material(&self, _material: MaterialNativo) -> Result<(), ErrorPlataforma> {
        Ok(())
    }
}
