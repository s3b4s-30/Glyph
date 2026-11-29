//! Biblioteca principal de Glyph: conecta el núcleo puro (`core`), los adaptadores
//! nativos por sistema operativo (`platform`), la bandeja del sistema (*system tray*)
//! y el ciclo de vida de ventanas bajo demanda en Tauri v2.

pub mod comandos;
pub mod core;
pub mod estado;
pub mod lexico_inicial;
pub mod platform;
pub mod ventanas;

use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent};
use thiserror::Error;

use crate::core::ErrorNucleo;
use crate::estado::EstadoAplicacion;
use crate::platform::{
    ActualizacionPopup, EventoTeclado, InterceptorTeclado, InyectorTexto, LocalizadorCursor,
    ProcesadorFlujoTeclado,
};

const ID_MENU_ABRIR_AJUSTES: &str = "abrir_ajustes";
const ID_MENU_ALTERNAR_MOTOR: &str = "alternar_motor";
const ID_MENU_SALIR: &str = "salir";

/// Errores de nivel superior durante el arranque o ejecución de Glyph.
#[derive(Debug, Error)]
pub enum ErrorAplicacion {
    #[error("Error en el entorno de ejecución de Tauri: {0}")]
    Tauri(#[from] tauri::Error),

    #[error("Error al inicializar el núcleo local de Glyph: {0}")]
    Nucleo(#[from] ErrorNucleo),
}

/// Inicia el proceso residente de Glyph con bandeja del sistema, motor en segundo plano
/// y ventanas creadas exclusivamente bajo demanda.
pub fn ejecutar() -> Result<(), ErrorAplicacion> {
    #[cfg(target_os = "windows")]
    let Some(guardia_instancia) =
        crate::platform::windows::AdaptadorWindows::intentar_adquirir_instancia_unica()
    else {
        return Ok(());
    };

    let aplicacion = tauri::Builder::default()
        .setup(move |app| {
            let directorio_datos = app.path().app_local_data_dir()?;
            let estado = EstadoAplicacion::inicializar_en_directorio(&directorio_datos)
                .map_err(|e| std::io::Error::other(e.to_string()))?;

            let interceptor = iniciar_hilo_motor_segundo_plano(app.handle().clone(), &estado);
            app.manage(Mutex::new(interceptor));
            app.manage(Arc::clone(&estado));

            configurar_bandeja_sistema(app.handle(), &estado)?;

            #[cfg(target_os = "windows")]
            iniciar_escucha_instancia_unica(app.handle().clone(), guardia_instancia);

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            comandos::obtener_estado_inicial_popup,
            comandos::obtener_resumen_panel,
            comandos::guardar_preferencias_usuario,
            comandos::alternar_motor_autocorreccion,
            comandos::agregar_palabra_diccionario,
            comandos::agregar_reemplazo_personal,
            comandos::exportar_conocimiento_json,
            comandos::exportar_conocimiento_archivo,
            comandos::importar_conocimiento_json,
            comandos::importar_conocimiento_archivo,
        ])
        .build(tauri::generate_context!())?;

    aplicacion.run(|app_handle, evento| {
        if let RunEvent::ExitRequested { api, .. } = evento {
            let salida_autorizada = app_handle
                .try_state::<Arc<EstadoAplicacion>>()
                .is_some_and(|estado| estado.salida_autorizada.load(Ordering::Acquire));

            if !salida_autorizada {
                // Al cerrar la ventana de Ajustes se destruye su WebView para liberar RAM,
                // pero se impide que Tauri finalice el proceso residente en segundo plano.
                api.prevent_exit();
            } else if let Some(guardia_hook) =
                app_handle.try_state::<Mutex<Option<Box<dyn InterceptorTeclado>>>>()
            {
                if let Ok(mut contenedor) = guardia_hook.lock() {
                    if let Some(mut hook) = contenedor.take() {
                        let _ = hook.detener_escucha();
                    }
                }
            }
        }
    });

    Ok(())
}

fn configurar_bandeja_sistema(
    app: &AppHandle,
    estado: &Arc<EstadoAplicacion>,
) -> Result<(), tauri::Error> {
    let texto_motor = if estado.motor_activo.load(Ordering::Acquire) {
        "Pausar autocorrección"
    } else {
        "Reanudar autocorrección"
    };

    let item_ajustes =
        MenuItemBuilder::with_id(ID_MENU_ABRIR_AJUSTES, "Abrir configuración y diccionario")
            .build(app)?;
    let item_alternar =
        MenuItemBuilder::with_id(ID_MENU_ALTERNAR_MOTOR, texto_motor).build(app)?;
    let item_salir = MenuItemBuilder::with_id(ID_MENU_SALIR, "Salir de Glyph").build(app)?;

    let menu = MenuBuilder::new(app)
        .item(&item_ajustes)
        .item(&item_alternar)
        .separator()
        .item(&item_salir)
        .build()?;

    let item_alternar_clon = item_alternar.clone();

    let mut constructor = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Glyph — Autocorrector inteligente offline")
        .show_menu_on_left_click(false)
        .on_menu_event(move |app_menu, evento| match evento.id().as_ref() {
            ID_MENU_ABRIR_AJUSTES => {
                if let Some(est) = app_menu.try_state::<Arc<EstadoAplicacion>>() {
                    if let Ok(prefs) = est.obtener_preferencias() {
                        let _ = ventanas::abrir_ventana_ajustes(app_menu, &prefs);
                    }
                }
            }
            ID_MENU_ALTERNAR_MOTOR => {
                if let Some(est) = app_menu.try_state::<Arc<EstadoAplicacion>>() {
                    let nuevo_estado = !est.motor_activo.load(Ordering::Acquire);
                    if let Ok(mut prefs) = est.obtener_preferencias() {
                        prefs.autocorreccion_activa = nuevo_estado;
                        let _ = est.guardar_preferencias(prefs.clone());
                        ventanas::notificar_cambio_preferencias(app_menu, &prefs);
                    }
                    if !nuevo_estado {
                        ventanas::destruir_popup_sugerencia(app_menu);
                    }
                    let etiqueta = if nuevo_estado {
                        "Pausar autocorrección"
                    } else {
                        "Reanudar autocorrección"
                    };
                    let _ = item_alternar_clon.set_text(etiqueta);
                }
            }
            ID_MENU_SALIR => {
                if let Some(est) = app_menu.try_state::<Arc<EstadoAplicacion>>() {
                    est.salida_autorizada.store(true, Ordering::Release);
                }
                app_menu.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|bandeja, evento| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = evento
            {
                let app_click = bandeja.app_handle();
                if let Some(est) = app_click.try_state::<Arc<EstadoAplicacion>>() {
                    if let Ok(prefs) = est.obtener_preferencias() {
                        let _ = ventanas::abrir_ventana_ajustes(app_click, &prefs);
                    }
                }
            }
        });

    if let Some(icono) = app.default_window_icon().cloned() {
        constructor = constructor.icon(icono);
    }

    let _bandeja = constructor.build(app)?;
    Ok(())
}

fn iniciar_hilo_motor_segundo_plano(
    app: AppHandle,
    estado: &Arc<EstadoAplicacion>,
) -> Option<Box<dyn InterceptorTeclado>> {
    let (tx_eventos, rx_eventos) = mpsc::channel::<EventoTeclado>();
    let (mut interceptor, inyector) = crear_par_teclado_plataforma();

    if let Err(err) =
        interceptor.iniciar_escucha(tx_eventos, Arc::clone(&estado.bandera_tab_activa))
    {
        eprintln!("Aviso al iniciar escucha global de teclado: {err}");
        return None;
    }

    let estado_hilo = Arc::clone(estado);
    let _ = thread::Builder::new()
        .name("glyph-procesador-escritura".to_string())
        .spawn(move || {
            let localizador = crear_localizador_plataforma();
            let mut procesador =
                ProcesadorFlujoTeclado::nuevo(Arc::clone(&estado_hilo.bandera_tab_activa));

            while let Ok(evento) = rx_eventos.recv() {
                if !estado_hilo.motor_activo.load(Ordering::Acquire) {
                    if let Ok(mut motor) = estado_hilo.motor.lock() {
                        let _ = procesador.procesar_evento(
                            EventoTeclado::CambioContexto,
                            &mut motor,
                            inyector.as_ref(),
                        );
                    }
                    continue;
                }

                let actualizacion = {
                    let Ok(mut motor) = estado_hilo.motor.lock() else {
                        continue;
                    };
                    procesador.procesar_evento(evento, &mut motor, inyector.as_ref())
                };

                match actualizacion {
                    Ok(ActualizacionPopup::Mostrar(sugerencia)) => {
                        if let Ok(mut ultima) = estado_hilo.ultima_sugerencia_popup.write() {
                            *ultima = Some(sugerencia.clone());
                        }
                        let coordenada = localizador.obtener_posicion_cursor().ok().flatten();
                        let material = estado_hilo
                            .obtener_preferencias()
                            .map(|p| p.tema.a_material_plataforma())
                            .unwrap_or(crate::platform::MaterialNativo::Mica);
                        let _ = ventanas::mostrar_popup_sugerencia(
                            &app,
                            &sugerencia,
                            coordenada,
                            material,
                        );
                    }
                    Ok(ActualizacionPopup::Reubicar) => {
                        let coordenada = localizador.obtener_posicion_cursor().ok().flatten();
                        ventanas::reubicar_popup_sugerencia(&app, coordenada);
                    }
                    Ok(ActualizacionPopup::Ocultar) => {
                        if let Ok(mut ultima) = estado_hilo.ultima_sugerencia_popup.write() {
                            *ultima = None;
                        }
                        ventanas::ocultar_popup_sugerencia(&app);
                    }
                    Ok(ActualizacionPopup::SinCambios) | Err(_) => {}
                }
            }
        });

    Some(interceptor)
}

#[cfg(target_os = "windows")]
fn iniciar_escucha_instancia_unica(
    app: AppHandle,
    guardia: crate::platform::windows::GuardiaInstanciaUnica,
) {
    let _ = thread::Builder::new()
        .name("glyph-instancia-unica".to_string())
        .spawn(move || {
            while guardia.esperar_solicitud_mostrar_ajustes() {
                let saliendo = app
                    .try_state::<Arc<EstadoAplicacion>>()
                    .is_some_and(|est| est.salida_autorizada.load(Ordering::Acquire));
                if saliendo {
                    break;
                }
                if let Some(est) = app.try_state::<Arc<EstadoAplicacion>>() {
                    if let Ok(prefs) = est.obtener_preferencias() {
                        let _ = ventanas::abrir_ventana_ajustes(&app, &prefs);
                    }
                }
            }
        });
}

fn crear_par_teclado_plataforma() -> (Box<dyn InterceptorTeclado>, Box<dyn InyectorTexto>) {
    #[cfg(target_os = "windows")]
    {
        let sincronizador = crate::platform::windows::SincronizadorInyeccion::nuevo();
        let interceptor = Box::new(
            crate::platform::windows::AdaptadorWindows::con_sincronizador(Arc::clone(
                &sincronizador,
            )),
        );
        let inyector = Box::new(
            crate::platform::windows::AdaptadorWindows::con_sincronizador(sincronizador),
        );
        (interceptor, inyector)
    }

    #[cfg(target_os = "macos")]
    {
        (
            Box::new(crate::platform::macos::AdaptadorMacos::nuevo()),
            Box::new(crate::platform::macos::AdaptadorMacos::nuevo()),
        )
    }
}

fn crear_localizador_plataforma() -> Box<dyn LocalizadorCursor> {
    #[cfg(target_os = "windows")]
    {
        Box::new(crate::platform::windows::AdaptadorWindows::nuevo())
    }

    #[cfg(target_os = "macos")]
    {
        Box::new(crate::platform::macos::AdaptadorMacos::nuevo())
    }
}
