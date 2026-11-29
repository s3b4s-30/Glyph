//! Comandos IPC de Tauri v2 para comunicar el frontend bajo demanda con el motor Rust.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, State};

use crate::core::{
    EntradaBigrama, EntradaLexica, ModoImportacion, ParReemplazo, RechazoCorreccion,
    ResumenImportacion, SugerenciaTab,
};
use crate::estado::{EstadoAplicacion, PreferenciasUsuario};
use crate::ventanas;

/// Estado inicial leído por el mini-popup al montarse.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EstadoInicialPopup {
    pub sugerencia: Option<SugerenciaTab>,
    pub preferencias: PreferenciasUsuario,
}

/// Fotografía completa de configuración y aprendizaje para el panel bajo demanda.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumenPanelDatos {
    pub preferencias: PreferenciasUsuario,
    pub total_lexico_activo: usize,
    pub diccionario_personal: Vec<EntradaLexica>,
    pub reemplazos_aprendidos: Vec<ParReemplazo>,
    pub rechazos: Vec<RechazoCorreccion>,
    pub bigramas: Vec<EntradaBigrama>,
}

#[tauri::command]
pub fn obtener_estado_inicial_popup(
    estado: State<'_, Arc<EstadoAplicacion>>,
) -> Result<EstadoInicialPopup, String> {
    let preferencias = estado.obtener_preferencias()?;
    let sugerencia = estado
        .ultima_sugerencia_popup
        .read()
        .map(|s| s.clone())
        .map_err(|_| "No se pudo leer la sugerencia activa".to_string())?;

    Ok(EstadoInicialPopup {
        sugerencia,
        preferencias,
    })
}

#[tauri::command]
pub fn obtener_resumen_panel(
    estado: State<'_, Arc<EstadoAplicacion>>,
) -> Result<ResumenPanelDatos, String> {
    let preferencias = estado.obtener_preferencias()?;
    let motor = estado
        .motor
        .lock()
        .map_err(|_| "No se pudo acceder al motor lingüístico".to_string())?;

    let almacen = motor.almacen();
    Ok(ResumenPanelDatos {
        preferencias,
        total_lexico_activo: motor.indice().total_palabras(),
        diccionario_personal: almacen
            .obtener_diccionario_personal()
            .map_err(|e| e.to_string())?,
        reemplazos_aprendidos: almacen
            .obtener_todos_los_reemplazos()
            .map_err(|e| e.to_string())?,
        rechazos: almacen.obtener_rechazos().map_err(|e| e.to_string())?,
        bigramas: almacen
            .obtener_todos_los_bigramas()
            .map_err(|e| e.to_string())?,
    })
}

#[tauri::command]
pub fn guardar_preferencias_usuario(
    app: AppHandle,
    estado: State<'_, Arc<EstadoAplicacion>>,
    preferencias: PreferenciasUsuario,
) -> Result<(), String> {
    estado.guardar_preferencias(preferencias.clone())?;
    if !preferencias.autocorreccion_activa {
        if let Ok(mut sug) = estado.ultima_sugerencia_popup.write() {
            *sug = None;
        }
        ventanas::destruir_popup_sugerencia(&app);
    }
    ventanas::notificar_cambio_preferencias(&app, &preferencias);
    Ok(())
}

#[tauri::command]
pub fn alternar_motor_autocorreccion(
    app: AppHandle,
    estado: State<'_, Arc<EstadoAplicacion>>,
    activo: bool,
) -> Result<PreferenciasUsuario, String> {
    let mut prefs = estado.obtener_preferencias()?;
    prefs.autocorreccion_activa = activo;
    estado.guardar_preferencias(prefs.clone())?;

    if !activo {
        estado.bandera_tab_activa.store(false, Ordering::Release);
        if let Ok(mut sug) = estado.ultima_sugerencia_popup.write() {
            *sug = None;
        }
        ventanas::destruir_popup_sugerencia(&app);
    }
    ventanas::notificar_cambio_preferencias(&app, &prefs);
    Ok(prefs)
}

#[tauri::command]
pub fn agregar_palabra_diccionario(
    estado: State<'_, Arc<EstadoAplicacion>>,
    palabra: String,
) -> Result<(), String> {
    let limpia = palabra.trim();
    if limpia.is_empty() {
        return Err("La palabra no puede estar vacía".to_string());
    }

    let mut motor = estado
        .motor
        .lock()
        .map_err(|_| "No se pudo acceder al motor lingüístico".to_string())?;
    motor
        .almacen()
        .registrar_uso_palabra(limpia, 5, true)
        .map_err(|e| e.to_string())?;
    motor
        .reconstruir_indice_memoria()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn agregar_reemplazo_personal(
    estado: State<'_, Arc<EstadoAplicacion>>,
    palabra_escrita: String,
    palabra_preferida: String,
) -> Result<(), String> {
    let origen = palabra_escrita.trim();
    let destino = palabra_preferida.trim();
    if origen.is_empty() || destino.is_empty() {
        return Err("Debes indicar tanto la forma escrita como su corrección preferida".to_string());
    }

    let mut motor = estado
        .motor
        .lock()
        .map_err(|_| "No se pudo acceder al motor lingüístico".to_string())?;
    motor
        .almacen()
        .registrar_reemplazo(origen, destino, 5)
        .map_err(|e| e.to_string())?;
    motor
        .reconstruir_indice_memoria()
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn exportar_conocimiento_json(
    estado: State<'_, Arc<EstadoAplicacion>>,
) -> Result<String, String> {
    let motor = estado
        .motor
        .lock()
        .map_err(|_| "No se pudo acceder al motor lingüístico".to_string())?;
    motor.exportar_json().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn exportar_conocimiento_archivo(
    estado: State<'_, Arc<EstadoAplicacion>>,
    ruta_destino: String,
) -> Result<(), String> {
    let ruta = Path::new(ruta_destino.trim());
    if ruta.as_os_str().is_empty() {
        return Err("Indica una ruta de destino válida".to_string());
    }

    let motor = estado
        .motor
        .lock()
        .map_err(|_| "No se pudo acceder al motor lingüístico".to_string())?;

    let es_sqlite = ruta
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "sqlite" | "sqlite3" | "db"));

    if es_sqlite {
        motor
            .exportar_archivo_sqlite(ruta)
            .map_err(|e| e.to_string())
    } else {
        motor.exportar_archivo_json(ruta).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn importar_conocimiento_json(
    estado: State<'_, Arc<EstadoAplicacion>>,
    contenido_json: String,
    fusionar: bool,
) -> Result<ResumenImportacion, String> {
    let modo = if fusionar {
        ModoImportacion::Fusionar
    } else {
        ModoImportacion::ReemplazarTodo
    };

    let mut motor = estado
        .motor
        .lock()
        .map_err(|_| "No se pudo acceder al motor lingüístico".to_string())?;
    motor
        .importar_json(&contenido_json, modo)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn importar_conocimiento_archivo(
    estado: State<'_, Arc<EstadoAplicacion>>,
    ruta_origen: String,
    fusionar: bool,
) -> Result<ResumenImportacion, String> {
    let ruta = Path::new(ruta_origen.trim());
    if ruta.as_os_str().is_empty() {
        return Err("Indica la ruta del archivo .json, *-seed.json o .sqlite".to_string());
    }

    let modo = if fusionar {
        ModoImportacion::Fusionar
    } else {
        ModoImportacion::ReemplazarTodo
    };

    let mut motor = estado
        .motor
        .lock()
        .map_err(|_| "No se pudo acceder al motor lingüístico".to_string())?;

    let es_sqlite = ruta
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "sqlite" | "sqlite3" | "db"));

    if es_sqlite {
        motor
            .importar_archivo_sqlite(ruta, modo)
            .map_err(|e| e.to_string())
    } else {
        motor
            .importar_archivo_json(ruta, modo)
            .map_err(|e| e.to_string())
    }
}
