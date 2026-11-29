//! Adaptador nativo de Windows (`WH_KEYBOARD_LL`, `SendInput`, `GetGUIThreadInfo` y DWM Mica/Acrylic).
//!
//! Principios de ingeniería aplicados para cero bloqueos y cero bucles:
//! 1. **Hilo exclusivo de mensajes Win32 con `thread_local!`:** el callback `WH_KEYBOARD_LL`
//!    accede a su canal `mpsc` y a `AtomicBool` sin un solo `Mutex`, respondiendo en
//!    microsegundos para impedir que Windows desconecte el hook (`LowLevelHooksTimeout`).
//! 2. **Filtro anti-bucle en nanosegundos:** toda tecla sintetizada por Glyph lleva
//!    `dwExtraInfo = MARCA_EVENTO_GLYPH` y se ignora de inmediato al inicio del hook.
//! 3. **Preservación de tildes muertas del español:** `ToUnicodeEx` se invoca con el flag
//!    `0x04` (no alterar el estado interno del teclado del kernel), evitando romper la
//!    escritura de vocales acentuadas (`á`, `é`, `í`, `ó`, `ú`, `ü`) en las aplicaciones.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE,
    DWMSBT_TRANSIENTWINDOW,
};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, SendInput, ToUnicodeEx, INPUT, INPUT_0,
    INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK, VK_CAPITAL,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LCONTROL, VK_LEFT, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetMessageW,
    GetWindowLongPtrW, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW,
    SetWindowLongPtrW, SetWindowsHookExW, UnhookWindowsHookEx, GUITHREADINFO, GWL_EXSTYLE,
    HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT,
    WM_SYSKEYDOWN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::{
    AdaptadorMaterialVentana, CoordenadaPantalla, ErrorPlataforma, EventoTeclado,
    InterceptorTeclado, InyectorTexto, LocalizadorCursor, MaterialNativo, OrigenCoordenada,
    MARCA_EVENTO_GLYPH,
};

/// Flag de `ToUnicodeEx` (Windows 10 1607+) para traducir pulsaciones sin consumir
/// el estado de teclas muertas (`´`, `¨`) del sistema operativo.
const FLAG_NO_ALTERAR_ESTADO_TECLADO: u32 = 0x04;

/// Desplazamiento vertical discreto al usar posición de respaldo para no cubrir el texto.
const DESPLAZAMIENTO_VERTICAL_POPUP_PX: i32 = 6;

const CODIGO_VK_Z: u32 = 0x5A;

struct ContextoHookLocal {
    emisor_eventos: Sender<EventoTeclado>,
    sugerencia_tab_activa: Arc<AtomicBool>,
}

thread_local! {
    static CONTEXTO_HOOK_HILO: RefCell<Option<ContextoHookLocal>> = const { RefCell::new(None) };
}

struct ControladorHiloHook {
    id_hilo_nativo: u32,
    manejador_hilo: JoinHandle<()>,
}

/// Implementación completa de los adaptadores nativos para Windows 10/11.
#[derive(Default)]
pub struct AdaptadorWindows {
    hilo_hook: Option<ControladorHiloHook>,
}

impl std::fmt::Debug for AdaptadorWindows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdaptadorWindows")
            .field("escucha_activa", &self.hilo_hook.is_some())
            .finish()
    }
}

impl AdaptadorWindows {
    #[must_use]
    pub fn nuevo() -> Self {
        Self { hilo_hook: None }
    }

    /// Determina en `O(1)` si el campo `dwExtraInfo` pertenece a una tecla inyectada por Glyph.
    #[must_use]
    pub const fn es_evento_propio(info_extra: usize) -> bool {
        info_extra == MARCA_EVENTO_GLYPH
    }

    #[must_use]
    pub const fn esta_escuchando(&self) -> bool {
        self.hilo_hook.is_some()
    }
}

impl Drop for AdaptadorWindows {
    fn drop(&mut self) {
        let _ = self.detener_escucha();
    }
}

impl InterceptorTeclado for AdaptadorWindows {
    fn iniciar_escucha(
        &mut self,
        emisor_eventos: Sender<EventoTeclado>,
        sugerencia_tab_activa: Arc<AtomicBool>,
    ) -> Result<(), ErrorPlataforma> {
        if self.hilo_hook.is_some() {
            return Ok(());
        }

        let (tx_arranque, rx_arranque) = mpsc::sync_channel::<Result<u32, ErrorPlataforma>>(1);

        let manejador = thread::Builder::new()
            .name("glyph-win32-keyboard-hook".to_string())
            .spawn(move || {
                ejecutar_bucle_hook_win32(emisor_eventos, sugerencia_tab_activa, &tx_arranque);
            })
            .map_err(|err| {
                ErrorPlataforma::FalloHookTeclado(format!(
                    "no se pudo iniciar el hilo dedicado del hook: {err}"
                ))
            })?;

        match rx_arranque.recv() {
            Ok(Ok(id_hilo_nativo)) => {
                self.hilo_hook = Some(ControladorHiloHook {
                    id_hilo_nativo,
                    manejador_hilo: manejador,
                });
                Ok(())
            }
            Ok(Err(error_plataforma)) => {
                let _ = manejador.join();
                Err(error_plataforma)
            }
            Err(_) => {
                let _ = manejador.join();
                Err(ErrorPlataforma::FalloHookTeclado(
                    "el hilo del hook finalizó inesperadamente durante el arranque".to_string(),
                ))
            }
        }
    }

    fn detener_escucha(&mut self) -> Result<(), ErrorPlataforma> {
        let Some(controlador) = self.hilo_hook.take() else {
            return Ok(());
        };

        // Envía WM_QUIT a la cola de mensajes del hilo del hook para despertar GetMessageW al instante.
        let enviado: i32 =
            unsafe { PostThreadMessageW(controlador.id_hilo_nativo, WM_QUIT, 0, 0) };
        if enviado == 0 {
            return Err(ErrorPlataforma::FalloHookTeclado(
                "no se pudo enviar señal de cierre (WM_QUIT) al hilo del hook".to_string(),
            ));
        }

        controlador.manejador_hilo.join().map_err(|_| {
            ErrorPlataforma::FalloHookTeclado("error al esperar el cierre del hilo Win32".to_string())
        })
    }
}

impl InyectorTexto for AdaptadorWindows {
    fn reemplazar_palabra(
        &self,
        caracteres_a_borrar: usize,
        reemplazo: &str,
    ) -> Result<(), ErrorPlataforma> {
        if caracteres_a_borrar > 0 {
            // Permite que la tecla delimitadora física (Espacio) termine de asentarse en la
            // cola de mensajes de la aplicación activa antes de emitir los borrados VK_BACK.
            thread::sleep(Duration::from_millis(12));
            let lote_borrado = construir_lote_entradas_win32(caracteres_a_borrar, "");
            enviar_lote_send_input(&lote_borrado)?;

            if !reemplazo.is_empty() {
                // Breve separación para que controles Chromium, Electron y WinUI 3 procesen
                // el borrado antes de recibir las unidades UTF-16 KEYEVENTF_UNICODE.
                thread::sleep(Duration::from_millis(8));
            }
        }

        if !reemplazo.is_empty() {
            let lote_texto = construir_lote_entradas_win32(0, reemplazo);
            enviar_lote_send_input(&lote_texto)?;
        }

        Ok(())
    }

    fn insertar_texto(&self, texto: &str) -> Result<(), ErrorPlataforma> {
        let lote = construir_lote_entradas_win32(0, texto);
        enviar_lote_send_input(&lote)
    }
}

impl LocalizadorCursor for AdaptadorWindows {
    fn obtener_posicion_cursor(&self) -> Result<Option<CoordenadaPantalla>, ErrorPlataforma> {
        unsafe {
            let ventana_activa: HWND = GetForegroundWindow();
            if !ventana_activa.is_null() {
                let id_hilo = GetWindowThreadProcessId(ventana_activa, null_mut());
                if id_hilo != 0 {
                    let mut info_gui: GUITHREADINFO = zeroed();
                    info_gui.cbSize = u32::try_from(size_of::<GUITHREADINFO>()).unwrap_or(0);

                    if GetGUIThreadInfo(id_hilo, &mut info_gui) != 0
                        && !info_gui.hwndCaret.is_null()
                    {
                        let mut punto = POINT {
                            x: info_gui.rcCaret.right,
                            y: info_gui.rcCaret.bottom + DESPLAZAMIENTO_VERTICAL_POPUP_PX,
                        };
                        if ClientToScreen(info_gui.hwndCaret, &mut punto) != 0 {
                            return Ok(Some(CoordenadaPantalla {
                                x: punto.x,
                                y: punto.y,
                                origen: OrigenCoordenada::CaretNativo,
                            }));
                        }
                    }
                }
            }

            let mut cursor: POINT = zeroed();
            if GetCursorPos(&mut cursor) != 0 {
                return Ok(Some(CoordenadaPantalla {
                    x: cursor.x,
                    y: cursor.y + (DESPLAZAMIENTO_VERTICAL_POPUP_PX * 3),
                    origen: OrigenCoordenada::PunteroRespaldo,
                }));
            }
        }

        Ok(None)
    }
}

impl AdaptadorMaterialVentana for AdaptadorWindows {
    fn aplicar_material_nativo(
        &self,
        identificador_ventana: isize,
        material: MaterialNativo,
    ) -> Result<(), ErrorPlataforma> {
        if identificador_ventana == 0 {
            return Err(ErrorPlataforma::FalloVentanaNativa(
                "el identificador HWND proporcionado es nulo".to_string(),
            ));
        }

        let hwnd = identificador_ventana as HWND;
        let tipo_backdrop: i32 = match material {
            MaterialNativo::Solido => DWMSBT_NONE,
            MaterialNativo::Mica | MaterialNativo::LiquidGlass => DWMSBT_MAINWINDOW,
            MaterialNativo::Acrylic => DWMSBT_TRANSIENTWINDOW,
        };

        let resultado = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE as u32,
                (&raw const tipo_backdrop).cast::<c_void>(),
                u32::try_from(size_of::<i32>()).unwrap_or(4),
            )
        };

        if resultado < 0 {
            return Err(ErrorPlataforma::FalloVentanaNativa(format!(
                "DwmSetWindowAttribute devolvió HRESULT 0x{resultado:08X}"
            )));
        }

        Ok(())
    }

    fn configurar_popup_sin_foco(
        &self,
        identificador_ventana: isize,
    ) -> Result<(), ErrorPlataforma> {
        if identificador_ventana == 0 {
            return Err(ErrorPlataforma::FalloVentanaNativa(
                "el identificador HWND del popup es nulo".to_string(),
            ));
        }

        let hwnd = identificador_ventana as HWND;
        unsafe {
            let estilo_actual = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let nuevo_estilo =
                estilo_actual | (WS_EX_NOACTIVATE as isize) | (WS_EX_TOOLWINDOW as isize);
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, nuevo_estilo);
        }
        Ok(())
    }
}

fn ejecutar_bucle_hook_win32(
    emisor_eventos: Sender<EventoTeclado>,
    sugerencia_tab_activa: Arc<AtomicBool>,
    tx_arranque: &mpsc::SyncSender<Result<u32, ErrorPlataforma>>,
) {
    unsafe {
        // Fuerza la creación inmediata de la cola de mensajes del hilo antes de publicar su ID.
        let mut msg_inicial: MSG = zeroed();
        let _ = PeekMessageW(&mut msg_inicial, null_mut(), 0, 0, PM_NOREMOVE);

        let id_hilo = GetCurrentThreadId();

        CONTEXTO_HOOK_HILO.with(|celda| {
            *celda.borrow_mut() = Some(ContextoHookLocal {
                emisor_eventos,
                sugerencia_tab_activa,
            });
        });

        let manejador_hook: HHOOK =
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(procedimiento_hook_teclado_ll), null_mut(), 0);

        if manejador_hook.is_null() {
            CONTEXTO_HOOK_HILO.with(|celda| {
                *celda.borrow_mut() = None;
            });
            let _ = tx_arranque.send(Err(ErrorPlataforma::FalloHookTeclado(
                "SetWindowsHookExW(WH_KEYBOARD_LL) devolvió un manejador nulo".to_string(),
            )));
            return;
        }

        let _ = tx_arranque.send(Ok(id_hilo));

        let mut mensaje: MSG = zeroed();
        while GetMessageW(&mut mensaje, null_mut(), 0, 0) > 0 {}

        let _ = UnhookWindowsHookEx(manejador_hook);
        CONTEXTO_HOOK_HILO.with(|celda| {
            *celda.borrow_mut() = None;
        });
    }
}

unsafe extern "system" fn procedimiento_hook_teclado_ll(
    codigo: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if codigo == (HC_ACTION as i32) && lparam != 0 {
        let info_tecla = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };

        // 1. Defensa anti-bucle inmediata: ignora cualquier evento generado por el propio Glyph.
        if AdaptadorWindows::es_evento_propio(info_tecla.dwExtraInfo) {
            return unsafe { CallNextHookEx(null_mut(), codigo, wparam, lparam) };
        }

        let mensaje = u32::try_from(wparam).unwrap_or(0);
        if mensaje == WM_KEYDOWN || mensaje == WM_SYSKEYDOWN {
            let ctrl_activo = tecla_presionada(i32::from(VK_CONTROL));
            let alt_activo = tecla_presionada(i32::from(VK_MENU));
            let alt_gr_activo = tecla_presionada(i32::from(VK_RMENU));
            let win_activo =
                tecla_presionada(i32::from(VK_LWIN)) || tecla_presionada(i32::from(VK_RWIN));
            let shift_activo = tecla_presionada(i32::from(VK_SHIFT));

            let consumir_evento = CONTEXTO_HOOK_HILO.with(|celda| {
                let prestamo = celda.borrow();
                let Some(ctx) = prestamo.as_ref() else {
                    return false;
                };

                let popup_activo = ctx.sugerencia_tab_activa.load(Ordering::Acquire);

                if es_tecla_modificadora_pura(info_tecla.vkCode) {
                    if win_activo || (alt_activo && !alt_gr_activo) {
                        let _ = ctx.emisor_eventos.send(EventoTeclado::CancelarPopupEsc);
                    }
                    return false;
                }

                if let Some((evento, debe_consumir_tecla)) = clasificar_tecla_especial(
                    info_tecla.vkCode,
                    ctrl_activo && !alt_gr_activo,
                    alt_activo && !alt_gr_activo,
                    win_activo,
                    shift_activo,
                    popup_activo,
                ) {
                    if debe_consumir_tecla {
                        ctx.sugerencia_tab_activa.store(false, Ordering::Release);
                    }
                    let _ = ctx.emisor_eventos.send(evento);
                    return debe_consumir_tecla;
                }

                if let Some(caracter) =
                    traducir_caracter_unicode_seguro(info_tecla.vkCode, info_tecla.scanCode)
                {
                    if caracter.is_alphabetic() || caracter == '-' {
                        let _ = ctx.emisor_eventos.send(EventoTeclado::Caracter(caracter));
                    } else if matches!(
                        caracter,
                        '.' | ',' | ';' | ':' | '?' | '!' | '¿' | '¡' | ')' | ']' | '}' | '"'
                    ) {
                        let _ = ctx
                            .emisor_eventos
                            .send(EventoTeclado::DelimitadorPuntuacion(caracter));
                    } else if !caracter.is_control() {
                        let _ = ctx.emisor_eventos.send(EventoTeclado::CambioContexto);
                    }
                }

                false
            });

            if consumir_evento {
                return 1;
            }
        }
    }

    unsafe { CallNextHookEx(null_mut(), codigo, wparam, lparam) }
}

#[must_use]
pub const fn es_tecla_modificadora_pura(vk_code: u32) -> bool {
    matches!(
        vk_code as u16,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_CAPITAL
            | VK_LWIN
            | VK_RWIN
    )
}

/// Clasifica teclas de control, navegación, `Espacio`, `Tab` y `Ctrl+Z` de forma pura y determinista.
///
/// Devuelve `Some((EventoTeclado, consumir_tecla))` si se trata de una tecla estructural, o `None`
/// cuando debe delegarse a la traducción Unicode de caracteres imprimibles.
#[must_use]
pub fn clasificar_tecla_especial(
    vk_code: u32,
    ctrl_puro: bool,
    alt_puro: bool,
    win_activo: bool,
    shift_activo: bool,
    sugerencia_tab_visible: bool,
) -> Option<(EventoTeclado, bool)> {
    if es_tecla_modificadora_pura(vk_code) {
        return (alt_puro || win_activo).then_some((EventoTeclado::CancelarPopupEsc, false));
    }

    if ctrl_puro && !alt_puro && !win_activo && !shift_activo && vk_code == CODIGO_VK_Z {
        return Some((EventoTeclado::DeshacerAtajo, false));
    }

    if ctrl_puro || alt_puro || win_activo {
        return Some((EventoTeclado::CambioContexto, false));
    }

    match vk_code as u16 {
        VK_TAB => {
            if sugerencia_tab_visible && !shift_activo {
                Some((EventoTeclado::AceptarSugerenciaTab, true))
            } else {
                Some((EventoTeclado::CambioContexto, false))
            }
        }
        VK_ESCAPE => {
            if sugerencia_tab_visible {
                Some((EventoTeclado::CancelarPopupEsc, false))
            } else {
                Some((EventoTeclado::CambioContexto, false))
            }
        }
        VK_SPACE => Some((EventoTeclado::Espacio, false)),
        VK_BACK => Some((EventoTeclado::Retroceso, false)),
        VK_DELETE => Some((EventoTeclado::Suprimir, false)),
        VK_RETURN | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR
        | VK_NEXT => Some((EventoTeclado::CambioContexto, false)),
        _ => None,
    }
}

/// Construye un lote atómico `Vec<INPUT>` marcado con `MARCA_EVENTO_GLYPH`:
/// primero `caracteres_a_borrar` pulsaciones `VK_BACK` y luego cada unidad UTF-16 de `texto`.
#[must_use]
pub fn construir_lote_entradas_win32(caracteres_a_borrar: usize, texto: &str) -> Vec<INPUT> {
    let unidades_utf16: Vec<u16> = texto.encode_utf16().collect();
    let total_pares = caracteres_a_borrar.saturating_add(unidades_utf16.len());
    let mut entradas = Vec::with_capacity(total_pares.saturating_mul(2));

    for _ in 0..caracteres_a_borrar {
        entradas.push(crear_input_tecla_virtual(VK_BACK, false));
        entradas.push(crear_input_tecla_virtual(VK_BACK, true));
    }

    for unidad in unidades_utf16 {
        entradas.push(crear_input_unicode(unidad, false));
        entradas.push(crear_input_unicode(unidad, true));
    }

    entradas
}

fn crear_input_tecla_virtual(vk: u16, liberar: bool) -> INPUT {
    let dw_flags = if liberar { KEYEVENTF_KEYUP } else { 0 };
    let scan_code = if vk == VK_BACK { 0x0E } else { 0 };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan_code,
                dwFlags: dw_flags,
                time: 0,
                dwExtraInfo: MARCA_EVENTO_GLYPH,
            },
        },
    }
}

fn crear_input_unicode(unidad_utf16: u16, liberar: bool) -> INPUT {
    let dw_flags = if liberar {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unidad_utf16,
                dwFlags: dw_flags,
                time: 0,
                dwExtraInfo: MARCA_EVENTO_GLYPH,
            },
        },
    }
}

fn enviar_lote_send_input(entradas: &[INPUT]) -> Result<(), ErrorPlataforma> {
    if entradas.is_empty() {
        return Ok(());
    }

    let cantidad = u32::try_from(entradas.len()).map_err(|_| {
        ErrorPlataforma::FalloInyeccionTexto("el lote de teclas excede el límite Win32".to_string())
    })?;
    let tamano_estructura = i32::try_from(size_of::<INPUT>()).unwrap_or(40);

    let insertados = unsafe { SendInput(cantidad, entradas.as_ptr(), tamano_estructura) };
    if insertados != cantidad {
        return Err(ErrorPlataforma::FalloInyeccionTexto(format!(
            "SendInput solo procesó {insertados} de {cantidad} eventos (posible ventana elevada UIPI)"
        )));
    }
    Ok(())
}

unsafe fn tecla_presionada(vk: i32) -> bool {
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

unsafe fn traducir_caracter_unicode_seguro(vk_code: u32, scan_code: u32) -> Option<char> {
    unsafe {
        let mut estado_teclado = [0u8; 256];

        if tecla_presionada(i32::from(VK_SHIFT)) {
            estado_teclado[VK_SHIFT as usize] = 0x80;
        }
        if (GetKeyState(i32::from(VK_CAPITAL)) & 0x0001) != 0 {
            estado_teclado[VK_CAPITAL as usize] = 0x01;
        }
        if tecla_presionada(i32::from(VK_RMENU)) {
            estado_teclado[VK_CONTROL as usize] = 0x80;
            estado_teclado[VK_MENU as usize] = 0x80;
        }

        let ventana = GetForegroundWindow();
        let id_hilo_activo = if ventana.is_null() {
            0
        } else {
            GetWindowThreadProcessId(ventana, null_mut())
        };
        let disposicion = GetKeyboardLayout(id_hilo_activo);

        let mut bufer_utf16 = [0u16; 4];
        let longitud = ToUnicodeEx(
            vk_code,
            scan_code,
            estado_teclado.as_ptr(),
            bufer_utf16.as_mut_ptr(),
            i32::try_from(bufer_utf16.len()).unwrap_or(4),
            FLAG_NO_ALTERAR_ESTADO_TECLADO,
            disposicion,
        );

        if longitud <= 0 {
            return None;
        }

        let rebanada = &bufer_utf16[..(longitud as usize).min(bufer_utf16.len())];
        char::decode_utf16(rebanada.iter().copied())
            .next()
            .and_then(Result::ok)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn estampa_marca_evento_glyph_en_todos_los_eventos_send_input() {
        let lote = construir_lote_entradas_win32(3, "canción ");

        // 3 borrados (6 eventos) + 8 unidades UTF-16 en "canción " (16 eventos) = 22 eventos
        assert_eq!(lote.len(), 22);

        for entrada in &lote {
            assert_eq!(entrada.r#type, INPUT_KEYBOARD);
            let extra = unsafe { entrada.Anonymous.ki.dwExtraInfo };
            assert!(AdaptadorWindows::es_evento_propio(extra));
        }

        // Los primeros 6 eventos son pares KEYDOWN / KEYUP de VK_BACK
        let primera = unsafe { lote[0].Anonymous.ki };
        let segunda = unsafe { lote[1].Anonymous.ki };
        assert_eq!(primera.wVk, VK_BACK);
        assert_eq!(primera.dwFlags, 0);
        assert_eq!(segunda.wVk, VK_BACK);
        assert_eq!(segunda.dwFlags, KEYEVENTF_KEYUP);
    }

    #[test]
    fn tab_solo_se_consume_cuando_existe_sugerencia_activa_y_sin_shift() {
        // Sin sugerencia visible: Tab NO se consume (pasa intacto a la aplicación activa)
        let sin_popup = clasificar_tecla_especial(u32::from(VK_TAB), false, false, false, false, false);
        assert_eq!(sin_popup, Some((EventoTeclado::CambioContexto, false)));

        // Con sugerencia visible: Tab SÍ se consume para insertar la sugerencia
        let con_popup = clasificar_tecla_especial(u32::from(VK_TAB), false, false, false, false, true);
        assert_eq!(con_popup, Some((EventoTeclado::AceptarSugerenciaTab, true)));

        // Shift+Tab nunca se intercepta (navegación inversa en formularios/IDEs)
        let shift_tab = clasificar_tecla_especial(u32::from(VK_TAB), false, false, false, true, true);
        assert_eq!(shift_tab, Some((EventoTeclado::CambioContexto, false)));

        // Ctrl+Z se detecta limpiamente como DeshacerAtajo sin consumirlo
        let ctrl_z = clasificar_tecla_especial(CODIGO_VK_Z, true, false, false, false, false);
        assert_eq!(ctrl_z, Some((EventoTeclado::DeshacerAtajo, false)));
    }
}
