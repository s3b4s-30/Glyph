//! Gestión de ventanas bajo demanda en Tauri v2:
//! - `"ajustes"`: se crea dinámicamente al abrirla desde la bandeja del sistema y se
//!   destruye por completo al cerrarla para liberar la memoria del proceso WebView.
//! - `"popup-sugerencia"`: mini-popup ultraligero de una sola sugerencia con
//!   `focusable: false` y estilo nativo sin activación (`WS_EX_NOACTIVATE` / `NSPanel`).

use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

use crate::core::SugerenciaTab;
use crate::estado::PreferenciasUsuario;
use crate::platform::{AdaptadorMaterialVentana, CoordenadaPantalla, MaterialNativo};

pub const ETIQUETA_VENTANA_AJUSTES: &str = "ajustes";
pub const ETIQUETA_VENTANA_POPUP: &str = "popup-sugerencia";
pub const EVENTO_SUGERENCIA_TAB: &str = "glyph://sugerencia-tab";
pub const EVENTO_PREFERENCIAS: &str = "glyph://preferencias-actualizadas";

/// Abre la ventana de configuración bajo demanda o la trae al frente si ya estaba abierta.
pub fn abrir_ventana_ajustes(
    app: &AppHandle,
    preferencias: &PreferenciasUsuario,
) -> Result<(), String> {
    if let Some(existente) = app.get_webview_window(ETIQUETA_VENTANA_AJUSTES) {
        let _ = existente.unminimize();
        let _ = existente.show();
        let _ = existente.set_focus();
        return Ok(());
    }

    let material = preferencias.tema.a_material_plataforma();
    let ventana = WebviewWindowBuilder::new(
        app,
        ETIQUETA_VENTANA_AJUSTES,
        WebviewUrl::App("index.html?vista=ajustes".into()),
    )
    .title("Glyph — Configuración y Aprendizaje")
    .inner_size(860.0, 640.0)
    .min_inner_size(680.0, 500.0)
    .center()
    .transparent(material != MaterialNativo::Solido)
    .build()
    .map_err(|e| format!("No se pudo crear la ventana de ajustes bajo demanda: {e}"))?;

    aplicar_material_sobre_webview(&ventana, material);
    Ok(())
}

/// Muestra y posiciona el mini-popup de una sola sugerencia sin robar jamás el foco activo.
pub fn mostrar_popup_sugerencia(
    app: &AppHandle,
    sugerencia: &SugerenciaTab,
    coordenada: Option<CoordenadaPantalla>,
    material: MaterialNativo,
) -> Result<(), String> {
    let popup = match app.get_webview_window(ETIQUETA_VENTANA_POPUP) {
        Some(existente) => existente,
        None => crear_popup_sin_foco(app, material)?,
    };

    if let Some(punto) = coordenada {
        let _ = popup.set_position(PhysicalPosition::new(punto.x, punto.y));
    }

    let _ = app.emit(EVENTO_SUGERENCIA_TAB, Some(sugerencia));
    let _ = popup.show();
    Ok(())
}

/// Actualiza únicamente la posición física de la píldora siguiendo el avance del caret sin emitir IPC extra.
pub fn reubicar_popup_sugerencia(app: &AppHandle, coordenada: Option<CoordenadaPantalla>) {
    if let (Some(popup), Some(punto)) =
        (app.get_webview_window(ETIQUETA_VENTANA_POPUP), coordenada)
    {
        let _ = popup.set_position(PhysicalPosition::new(punto.x, punto.y));
    }
}

/// Oculta de inmediato el mini-popup cuando se descarta o acepta la sugerencia `Tab`.
pub fn ocultar_popup_sugerencia(app: &AppHandle) {
    let _ = app.emit(EVENTO_SUGERENCIA_TAB, Option::<SugerenciaTab>::None);
    if let Some(popup) = app.get_webview_window(ETIQUETA_VENTANA_POPUP) {
        let _ = popup.hide();
    }
}

/// Destruye la instancia del mini-popup (por ejemplo, al pausar el motor) para liberar su WebView.
pub fn destruir_popup_sugerencia(app: &AppHandle) {
    if let Some(popup) = app.get_webview_window(ETIQUETA_VENTANA_POPUP) {
        let _ = popup.close();
    }
}

/// Propaga cambios de tema/material en vivo a cualquier ventana actualmente instanciada.
pub fn notificar_cambio_preferencias(app: &AppHandle, preferencias: &PreferenciasUsuario) {
    let material = preferencias.tema.a_material_plataforma();

    if let Some(ajustes) = app.get_webview_window(ETIQUETA_VENTANA_AJUSTES) {
        aplicar_material_sobre_webview(&ajustes, material);
    }

    let _ = app.emit(EVENTO_PREFERENCIAS, preferencias);
}

fn crear_popup_sin_foco(
    app: &AppHandle,
    _material: MaterialNativo,
) -> Result<WebviewWindow, String> {
    let popup = WebviewWindowBuilder::new(
        app,
        ETIQUETA_VENTANA_POPUP,
        WebviewUrl::App("index.html?vista=popup".into()),
    )
    .title("Glyph")
    .inner_size(340.0, 44.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .focusable(false)
    .resizable(false)
    .shadow(false)
    .visible(false)
    .build()
    .map_err(|e| format!("No se pudo inicializar el mini-popup sin foco: {e}"))?;

    if let Some(id_nativo) = obtener_identificador_nativo(&popup) {
        let adaptador = crear_adaptador_material();
        let _ = adaptador.configurar_popup_sin_foco(id_nativo);
    }

    Ok(popup)
}

fn aplicar_material_sobre_webview(ventana: &WebviewWindow, material: MaterialNativo) {
    if let Some(id_nativo) = obtener_identificador_nativo(ventana) {
        let adaptador = crear_adaptador_material();
        let _ = adaptador.aplicar_material_nativo(id_nativo, material);
    }
}

fn obtener_identificador_nativo(ventana: &WebviewWindow) -> Option<isize> {
    #[cfg(target_os = "windows")]
    {
        ventana.hwnd().ok().map(|h| h.0 as isize)
    }

    #[cfg(target_os = "macos")]
    {
        ventana.ns_window().ok().map(|p| p as isize)
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = ventana;
        None
    }
}

fn crear_adaptador_material() -> Box<dyn AdaptadorMaterialVentana> {
    #[cfg(target_os = "windows")]
    {
        Box::new(crate::platform::windows::AdaptadorWindows::nuevo())
    }

    #[cfg(target_os = "macos")]
    {
        Box::new(crate::platform::macos::AdaptadorMacos::nuevo())
    }
}
