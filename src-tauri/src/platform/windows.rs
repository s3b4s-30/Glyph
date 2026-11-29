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

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::core::BOOL as WinBool;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, IUIAutomationTextPattern2,
    IUIAutomationTextRange, UIA_TextPattern2Id, UIA_TextPatternId,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT,
    WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE,
    DWMSBT_TRANSIENTWINDOW,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentThreadId, SetEvent, WaitForSingleObject, INFINITE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, SendInput, ToUnicodeEx, INPUT, INPUT_0,
    INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK, VK_CAPITAL,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LCONTROL, VK_LEFT, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, SetWindowLongPtrW,
    SetWindowsHookExW, UnhookWindowsHookEx, GUITHREADINFO, GWL_EXSTYLE, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::{
    AdaptadorMaterialVentana, CoordenadaPantalla, ErrorPlataforma, EventoTeclado,
    InterceptorTeclado, InyectorTexto, LocalizadorCursor, MaterialNativo, OrigenCoordenada,
    MARCA_EVENTO_GLYPH,
};

/// Flag de `ToUnicodeEx` (Windows 10 1607+) para traducir pulsaciones sin consumir
/// el estado de teclas muertas (`´`, `¨`) del sistema operativo.
const FLAG_NO_ALTERAR_ESTADO_TECLADO: u32 = 0x04;

/// Separación vertical entre la línea de escritura y el borde de la píldora.
const SEPARACION_VERTICAL_TEXTO_PX: i32 = 6;
const MARGEN_BORDE_MONITOR_PX: i32 = 8;
const ANCHO_ESTIMADO_POPUP_PX: i32 = 340;
const ALTO_ESTIMADO_POPUP_PX: i32 = 44;

const CODIGO_VK_Z: u32 = 0x5A;

/// Área útil de un monitor en coordenadas físicas de pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectanguloMonitor {
    pub izquierda: i32,
    pub arriba: i32,
    pub derecha: i32,
    pub abajo: i32,
}

#[derive(Debug, Clone, Copy)]
struct UltimoCaretConocido {
    hwnd_ventana: isize,
    x: i32,
    arriba: i32,
    abajo: i32,
}

#[derive(Debug, Default)]
pub struct SincronizadorInyeccion {
    en_curso: AtomicBool,
    teclas_retenidas_utf16: Mutex<Vec<u16>>,
}

impl SincronizadorInyeccion {
    #[must_use]
    pub fn nuevo() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn retener_texto(&self, caracter: char) {
        if let Ok(mut cola) = self.teclas_retenidas_utf16.lock() {
            let mut buf = [0u16; 2];
            cola.extend_from_slice(caracter.encode_utf16(&mut buf));
        }
    }

    fn extraer_retenidas(&self) -> Vec<u16> {
        let Ok(mut cola) = self.teclas_retenidas_utf16.lock() else {
            return Vec::new();
        };
        std::mem::take(&mut *cola)
    }
}

struct GuardiaInyeccion<'a> {
    sincronizador: &'a SincronizadorInyeccion,
}

impl<'a> GuardiaInyeccion<'a> {
    fn iniciar(sincronizador: &'a SincronizadorInyeccion) -> Self {
        sincronizador.en_curso.store(true, Ordering::SeqCst);
        Self { sincronizador }
    }
}

impl Drop for GuardiaInyeccion<'_> {
    fn drop(&mut self) {
        self.sincronizador.en_curso.store(false, Ordering::SeqCst);
    }
}

/// Guardia de instancia única del sistema operativo para impedir procesos `glyph.exe` duplicados.
pub struct GuardiaInstanciaUnica {
    manejador_mutex: isize,
    manejador_evento_mostrar: isize,
}

impl Drop for GuardiaInstanciaUnica {
    fn drop(&mut self) {
        unsafe {
            if self.manejador_evento_mostrar != 0 {
                let _ = CloseHandle(self.manejador_evento_mostrar as HANDLE);
            }
            if self.manejador_mutex != 0 {
                let _ = CloseHandle(self.manejador_mutex as HANDLE);
            }
        }
    }
}

impl GuardiaInstanciaUnica {
    /// Bloquea sin consumir CPU hasta que un segundo intento de abrir `glyph.exe` solicite mostrar Ajustes.
    #[must_use]
    pub fn esperar_solicitud_mostrar_ajustes(&self) -> bool {
        if self.manejador_evento_mostrar == 0 {
            return false;
        }
        unsafe {
            WaitForSingleObject(self.manejador_evento_mostrar as HANDLE, INFINITE) == WAIT_OBJECT_0
        }
    }
}

struct ContextoHookLocal {
    emisor_eventos: Sender<EventoTeclado>,
    sugerencia_tab_activa: Arc<AtomicBool>,
    sincronizador_inyeccion: Arc<SincronizadorInyeccion>,
    ultima_ventana_activa: Cell<isize>,
}

thread_local! {
    static CONTEXTO_HOOK_HILO: RefCell<Option<ContextoHookLocal>> = const { RefCell::new(None) };
    static CLIENTE_UIA_HILO: RefCell<Option<IUIAutomation>> = const { RefCell::new(None) };
}

struct ControladorHiloHook {
    id_hilo_nativo: u32,
    manejador_hilo: JoinHandle<()>,
}

/// Implementación completa de los adaptadores nativos para Windows 10/11.
#[derive(Default)]
pub struct AdaptadorWindows {
    hilo_hook: Option<ControladorHiloHook>,
    ultimo_caret: Mutex<Option<UltimoCaretConocido>>,
    sincronizador: Arc<SincronizadorInyeccion>,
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
        Self {
            hilo_hook: None,
            ultimo_caret: Mutex::new(None),
            sincronizador: SincronizadorInyeccion::nuevo(),
        }
    }

    #[must_use]
    pub fn con_sincronizador(sincronizador: Arc<SincronizadorInyeccion>) -> Self {
        Self {
            hilo_hook: None,
            ultimo_caret: Mutex::new(None),
            sincronizador,
        }
    }

    /// Adquiere el bloqueo global de instancia única en Windows.
    /// Si ya hay una instancia de Glyph abierta, le envía señal para mostrar Ajustes y devuelve `None`.
    #[must_use]
    pub fn intentar_adquirir_instancia_unica() -> Option<GuardiaInstanciaUnica> {
        let nombre_mutex: Vec<u16> = "Local\\ElytrasGlyphSingleInstanceMutex\0"
            .encode_utf16()
            .collect();
        let nombre_evento: Vec<u16> = "Local\\ElytrasGlyphShowSettingsEvent\0"
            .encode_utf16()
            .collect();

        unsafe {
            let mutex = CreateMutexW(null_mut(), 0, nombre_mutex.as_ptr());
            if mutex.is_null() {
                return None;
            }

            if GetLastError() == ERROR_ALREADY_EXISTS {
                let evento = CreateEventW(null_mut(), 0, 0, nombre_evento.as_ptr());
                if !evento.is_null() {
                    let _ = SetEvent(evento);
                    let _ = CloseHandle(evento);
                }
                let _ = CloseHandle(mutex);
                return None;
            }

            let evento = CreateEventW(null_mut(), 0, 0, nombre_evento.as_ptr());
            Some(GuardiaInstanciaUnica {
                manejador_mutex: mutex as isize,
                manejador_evento_mostrar: evento as isize,
            })
        }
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
        let sincronizador_clon = Arc::clone(&self.sincronizador);

        let manejador = thread::Builder::new()
            .name("glyph-win32-keyboard-hook".to_string())
            .spawn(move || {
                ejecutar_bucle_hook_win32(
                    emisor_eventos,
                    sugerencia_tab_activa,
                    sincronizador_clon,
                    &tx_arranque,
                );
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
        let resultado = {
            let _guardia = GuardiaInyeccion::iniciar(&self.sincronizador);

            if caracteres_a_borrar > 0 {
                thread::sleep(Duration::from_millis(2));
                let lote_borrado = construir_lote_entradas_win32(caracteres_a_borrar, "");
                enviar_lote_send_input(&lote_borrado)?;

                if !reemplazo.is_empty() {
                    thread::sleep(Duration::from_millis(2));
                }
            }

            if !reemplazo.is_empty() {
                let lote_texto = construir_lote_entradas_win32(0, reemplazo);
                enviar_lote_send_input(&lote_texto)?;
            }

            Ok(())
        };

        // Si el usuario pulsó alguna tecla durante los ~4 ms del reemplazo, la re-inyecta en orden exacto.
        let retenidas = self.sincronizador.extraer_retenidas();
        if !retenidas.is_empty() {
            let mut lote_cola = Vec::with_capacity(retenidas.len() * 2);
            for unidad in retenidas {
                lote_cola.push(crear_input_unicode(unidad, false));
                lote_cola.push(crear_input_unicode(unidad, true));
            }
            let _ = enviar_lote_send_input(&lote_cola);
        }

        resultado
    }

    fn insertar_texto(&self, texto: &str) -> Result<(), ErrorPlataforma> {
        let resultado = {
            let _guardia = GuardiaInyeccion::iniciar(&self.sincronizador);
            let lote = construir_lote_entradas_win32(0, texto);
            enviar_lote_send_input(&lote)
        };

        let retenidas = self.sincronizador.extraer_retenidas();
        if !retenidas.is_empty() {
            let mut lote_cola = Vec::with_capacity(retenidas.len() * 2);
            for unidad in retenidas {
                lote_cola.push(crear_input_unicode(unidad, false));
                lote_cola.push(crear_input_unicode(unidad, true));
            }
            let _ = enviar_lote_send_input(&lote_cola);
        }

        resultado
    }
}

impl LocalizadorCursor for AdaptadorWindows {
    fn obtener_posicion_cursor(&self) -> Result<Option<CoordenadaPantalla>, ErrorPlataforma> {
        unsafe {
            let ventana_activa: HWND = GetForegroundWindow();
            if ventana_activa.is_null() {
                return Ok(None);
            }

            let id_ventana_activa = ventana_activa as isize;
            let mut hwnd_foco: HWND = ventana_activa;
            let id_hilo = GetWindowThreadProcessId(ventana_activa, null_mut());

            // Nivel 1: Caret nativo Win32 (GetGUIThreadInfo + ClientToScreen)
            if id_hilo != 0 {
                let mut info_gui: GUITHREADINFO = zeroed();
                info_gui.cbSize = u32::try_from(size_of::<GUITHREADINFO>()).unwrap_or(0);

                if GetGUIThreadInfo(id_hilo, &mut info_gui) != 0 {
                    if !info_gui.hwndFocus.is_null() {
                        hwnd_foco = info_gui.hwndFocus;
                    }

                    if !info_gui.hwndCaret.is_null()
                        && (info_gui.rcCaret.right != 0
                            || info_gui.rcCaret.bottom != 0
                            || info_gui.rcCaret.top != 0)
                    {
                        let mut p_arriba = POINT {
                            x: info_gui.rcCaret.right,
                            y: info_gui.rcCaret.top,
                        };
                        let mut p_abajo = POINT {
                            x: info_gui.rcCaret.right,
                            y: info_gui.rcCaret.bottom,
                        };

                        if ClientToScreen(info_gui.hwndCaret, &mut p_arriba) != 0
                            && ClientToScreen(info_gui.hwndCaret, &mut p_abajo) != 0
                        {
                            self.guardar_ultimo_caret(
                                id_ventana_activa,
                                p_abajo.x,
                                p_arriba.y,
                                p_abajo.y,
                            );
                            let monitor = obtener_area_trabajo_monitor(p_abajo.x, p_abajo.y);
                            let (x, y) = calcular_posicion_pildora_en_monitor(
                                p_abajo.x, p_arriba.y, p_abajo.y, monitor,
                            );
                            return Ok(Some(CoordenadaPantalla {
                                x,
                                y,
                                origen: OrigenCoordenada::CaretNativo,
                            }));
                        }
                    }
                }
            }

            // Nivel 2: Windows UI Automation (Chrome, Edge, VS Code, Electron, WinUI 3)
            if let Some((x_uia, arriba_uia, abajo_uia)) =
                consultar_caret_o_campo_uia(id_ventana_activa, &self.ultimo_caret)
            {
                self.guardar_ultimo_caret(id_ventana_activa, x_uia, arriba_uia, abajo_uia);
                let monitor = obtener_area_trabajo_monitor(x_uia, abajo_uia);
                let (x, y) =
                    calcular_posicion_pildora_en_monitor(x_uia, arriba_uia, abajo_uia, monitor);
                return Ok(Some(CoordenadaPantalla {
                    x,
                    y,
                    origen: OrigenCoordenada::AccesibilidadTexto,
                }));
            }

            // Nivel 3: Último caret válido conocido dentro de la misma ventana activa
            if let Some(previo) = self.leer_ultimo_caret_ventana(id_ventana_activa) {
                let monitor = obtener_area_trabajo_monitor(previo.x, previo.abajo);
                let (x, y) = calcular_posicion_pildora_en_monitor(
                    previo.x,
                    previo.arriba,
                    previo.abajo,
                    monitor,
                );
                return Ok(Some(CoordenadaPantalla {
                    x,
                    y,
                    origen: OrigenCoordenada::AnclajeVentanaActiva,
                }));
            }

            // Nivel 4: Anclaje interno al control enfocado o ventana activa (nunca al ratón)
            let mut rect_ventana: RECT = zeroed();
            if GetWindowRect(hwnd_foco, &mut rect_ventana) != 0
                || GetWindowRect(ventana_activa, &mut rect_ventana) != 0
            {
                let x_base = rect_ventana.left.saturating_add(48);
                let alto_ventana = rect_ventana.bottom.saturating_sub(rect_ventana.top);
                let y_linea = if alto_ventana <= 180 {
                    rect_ventana.top
                } else {
                    rect_ventana.bottom.saturating_sub(96)
                };
                let monitor = obtener_area_trabajo_monitor(x_base, y_linea);
                let (x, y) = calcular_posicion_pildora_en_monitor(
                    x_base,
                    y_linea,
                    y_linea.saturating_add(24),
                    monitor,
                );
                return Ok(Some(CoordenadaPantalla {
                    x,
                    y,
                    origen: OrigenCoordenada::AnclajeVentanaActiva,
                }));
            }
        }

        Ok(None)
    }
}

impl AdaptadorWindows {
    fn guardar_ultimo_caret(&self, hwnd_ventana: isize, x: i32, arriba: i32, abajo: i32) {
        if let Ok(mut guardia) = self.ultimo_caret.lock() {
            *guardia = Some(UltimoCaretConocido {
                hwnd_ventana,
                x,
                arriba,
                abajo,
            });
        }
    }

    fn leer_ultimo_caret_ventana(&self, hwnd_ventana: isize) -> Option<UltimoCaretConocido> {
        let guardia = self.ultimo_caret.lock().ok()?;
        guardia.filter(|c| c.hwnd_ventana == hwnd_ventana)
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
    sincronizador_inyeccion: Arc<SincronizadorInyeccion>,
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
                sincronizador_inyeccion,
                ultima_ventana_activa: Cell::new(0),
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

                let ventana_actual = unsafe { GetForegroundWindow() } as isize;
                let previa = ctx.ultima_ventana_activa.get();
                if ventana_actual != 0 && ventana_actual != previa {
                    ctx.ultima_ventana_activa.set(ventana_actual);
                    if previa != 0 {
                        ctx.sugerencia_tab_activa.store(false, Ordering::Release);
                        let _ = ctx.emisor_eventos.send(EventoTeclado::CambioContexto);
                    }
                }

                let popup_activo = ctx.sugerencia_tab_activa.load(Ordering::Acquire);
                let inyectando = ctx.sincronizador_inyeccion.en_curso.load(Ordering::Acquire);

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
                    let retener_espacio = inyectando && evento == EventoTeclado::Espacio;
                    if retener_espacio {
                        ctx.sincronizador_inyeccion.retener_texto(' ');
                    }
                    let _ = ctx.emisor_eventos.send(evento);
                    return debe_consumir_tecla || retener_espacio;
                }

                if let Some(caracter) =
                    traducir_caracter_unicode_seguro(info_tecla.vkCode, info_tecla.scanCode)
                {
                    if es_caracter_parte_de_token(caracter) {
                        if inyectando {
                            ctx.sincronizador_inyeccion.retener_texto(caracter);
                        }
                        let _ = ctx.emisor_eventos.send(EventoTeclado::Caracter(caracter));
                        return inyectando;
                    } else if matches!(
                        caracter,
                        '.' | ',' | ';' | ':' | '?' | '!' | '¿' | '¡' | ')' | ']' | '}' | '"'
                    ) {
                        if inyectando {
                            ctx.sincronizador_inyeccion.retener_texto(caracter);
                        }
                        let _ = ctx
                            .emisor_eventos
                            .send(EventoTeclado::DelimitadorPuntuacion(caracter));
                        return inyectando;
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

/// Determina si un carácter Unicode pertenece al cuerpo continuo de una palabra o identificador
/// técnico (`snake_case`, dígitos `100ms`, correos `@`, rutas `/` o variables `$`), evitando
/// partir el token en dos antes de que `MotorDecision::debe_excluir_token` lo evalúe.
#[must_use]
pub fn es_caracter_parte_de_token(caracter: char) -> bool {
    caracter.is_alphabetic()
        || caracter.is_ascii_digit()
        || matches!(caracter, '-' | '_' | '@' | '/' | '\\' | '#' | '$')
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

    #[test]
    fn conserva_unidos_caracteres_de_tokens_tecnicos_sin_partir_en_cambio_contexto() {
        for c in ['a', 'ñ', 'é', '-', '_', '0', '9', '@', '/', '\\', '#', '$'] {
            assert!(
                es_caracter_parte_de_token(c),
                "el carácter '{c}' debe permanecer en el token"
            );
        }
        for separador in [' ', '.', ',', ';', '?', '!', '(', ')'] {
            assert!(!es_caracter_parte_de_token(separador));
        }
    }
}

/// Calcula las coordenadas finales `(x, y)` de la píldora alrededor del *caret* de texto:
/// prefiere colocarla justo debajo de la línea actual y la pasa automáticamente encima
/// del texto cuando está cerca del borde inferior del área de trabajo del monitor.
#[must_use]
pub fn calcular_posicion_pildora_en_monitor(
    caret_x: i32,
    caret_arriba: i32,
    caret_abajo: i32,
    monitor: RectanguloMonitor,
) -> (i32, i32) {
    let min_x = monitor.izquierda.saturating_add(MARGEN_BORDE_MONITOR_PX);
    let max_x = monitor
        .derecha
        .saturating_sub(ANCHO_ESTIMADO_POPUP_PX + MARGEN_BORDE_MONITOR_PX)
        .max(min_x);
    let x = caret_x.clamp(min_x, max_x);

    let y_debajo = caret_abajo.saturating_add(SEPARACION_VERTICAL_TEXTO_PX);
    let limite_inferior = monitor
        .abajo
        .saturating_sub(ALTO_ESTIMADO_POPUP_PX + MARGEN_BORDE_MONITOR_PX);

    let y = if y_debajo <= limite_inferior {
        y_debajo
    } else {
        caret_arriba
            .saturating_sub(ALTO_ESTIMADO_POPUP_PX + SEPARACION_VERTICAL_TEXTO_PX)
            .max(monitor.arriba.saturating_add(MARGEN_BORDE_MONITOR_PX))
    };

    (x, y)
}

unsafe fn obtener_area_trabajo_monitor(x: i32, y: i32) -> RectanguloMonitor {
    unsafe {
        let punto = POINT { x, y };
        let hmonitor = MonitorFromPoint(punto, MONITOR_DEFAULTTONEAREST);
        if !hmonitor.is_null() {
            let mut info: MONITORINFO = zeroed();
            info.cbSize = u32::try_from(size_of::<MONITORINFO>()).unwrap_or(0);
            if GetMonitorInfoW(hmonitor, &mut info) != 0 {
                return RectanguloMonitor {
                    izquierda: info.rcWork.left,
                    arriba: info.rcWork.top,
                    derecha: info.rcWork.right,
                    abajo: info.rcWork.bottom,
                };
            }
        }
        RectanguloMonitor {
            izquierda: 0,
            arriba: 0,
            derecha: 1920,
            abajo: 1040,
        }
    }
}

fn consultar_caret_o_campo_uia(
    hwnd_activo: isize,
    ultimo_caret: &Mutex<Option<UltimoCaretConocido>>,
) -> Option<(i32, i32, i32)> {
    CLIENTE_UIA_HILO.with(|celda| {
        if celda.borrow().is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                if let Ok(instancia) =
                    CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                {
                    *celda.borrow_mut() = Some(instancia);
                }
            }
        }

        let prestamo = celda.borrow();
        let uia = prestamo.as_ref()?;

        unsafe {
            let elemento = uia.GetFocusedElement().ok()?;

            // Intento A: IUIAutomationTextPattern2::GetCaretRange (exacto en Chromium/VS Code/WinUI 3)
            if let Ok(patron2) =
                elemento.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
            {
                let mut activo = WinBool::default();
                if let Ok(rango_caret) = patron2.GetCaretRange(&mut activo) {
                    if let Some(coords) = extraer_rectangulo_rango_uia(&rango_caret) {
                        return Some(coords);
                    }
                }
            }

            // Intento B: Selección activa de IUIAutomationTextPattern
            if let Ok(patron1) =
                elemento.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            {
                if let Ok(seleccion) = patron1.GetSelection() {
                    if let Ok(longitud) = seleccion.Length() {
                        if longitud > 0 {
                            if let Ok(rango) = seleccion.GetElement(0) {
                                if let Some(coords) = extraer_rectangulo_rango_uia(&rango) {
                                    return Some(coords);
                                }
                            }
                        }
                    }
                }
            }

            // Intento C: Rectángulo físico de la caja de texto enfocada (sin usar el ratón)
            if let Ok(rect_elem) = elemento.CurrentBoundingRectangle() {
                let ancho = rect_elem.right.saturating_sub(rect_elem.left);
                let alto = rect_elem.bottom.saturating_sub(rect_elem.top);
                if ancho > 16 && alto > 12 {
                    if let Ok(guardia) = ultimo_caret.lock() {
                        if let Some(prev) = *guardia {
                            if prev.hwnd_ventana == hwnd_activo
                                && prev.x >= rect_elem.left
                                && prev.x <= rect_elem.right
                                && prev.abajo >= rect_elem.top
                                && prev.arriba <= rect_elem.bottom
                            {
                                return Some((prev.x, prev.arriba, prev.abajo));
                            }
                        }
                    }

                    if alto <= 140 {
                        // Caja compacta (ej. barra de chat inferior, buscador o input): ancla sobre/bajo el campo
                        return Some((
                            rect_elem.left.saturating_add(20),
                            rect_elem.top,
                            rect_elem.bottom,
                        ));
                    }
                }
            }

            None
        }
    })
}

unsafe fn extraer_rectangulo_rango_uia(
    rango: &IUIAutomationTextRange,
) -> Option<(i32, i32, i32)> {
    unsafe {
        let arreglo = rango.GetBoundingRectangles().ok()?;
        if arreglo.is_null() {
            return None;
        }

        let resultado = (|| {
            let limite_inf = SafeArrayGetLBound(arreglo, 1).ok()?;
            let limite_sup = SafeArrayGetUBound(arreglo, 1).ok()?;
            if limite_sup - limite_inf + 1 < 4 {
                return None;
            }

            let mut valores = [0.0_f64; 4];
            for (desplazamiento, destino) in valores.iter_mut().enumerate() {
                let indice = limite_inf + i32::try_from(desplazamiento).unwrap_or(0);
                SafeArrayGetElement(arreglo, &indice, (destino as *mut f64).cast::<c_void>())
                    .ok()?;
            }

            let [izquierda, arriba, ancho, alto] = valores;
            if (izquierda == 0.0 && arriba == 0.0) || alto < 0.0 {
                return None;
            }

            let x = (izquierda + ancho.max(0.0)).round() as i32;
            let y_arriba = arriba.round() as i32;
            let y_abajo = (arriba + alto.max(16.0)).round() as i32;
            Some((x, y_arriba, y_abajo))
        })();

        let _ = SafeArrayDestroy(arreglo);
        resultado
    }
}

#[cfg(test)]
mod pruebas_posicionamiento_monitor {
    use super::*;

    #[test]
    fn coloca_debajo_en_zona_media_y_voltea_encima_en_borde_inferior() {
        let monitor = RectanguloMonitor {
            izquierda: 0,
            arriba: 0,
            derecha: 1920,
            abajo: 1040,
        };

        // 1. Escritura en mitad de la pantalla: aparece justo debajo del caret
        let (x_medio, y_medio) = calcular_posicion_pildora_en_monitor(400, 300, 322, monitor);
        assert_eq!(x_medio, 400);
        assert_eq!(y_medio, 322 + SEPARACION_VERTICAL_TEXTO_PX);

        // 2. Escritura en caja de chat inferior (y = 1015) y cerca del borde derecho (x = 1850):
        // voltea automáticamente ENCIMA de la línea y ajusta X para no cortarse.
        let (x_borde, y_borde) = calcular_posicion_pildora_en_monitor(1850, 992, 1015, monitor);
        assert!(x_borde + ANCHO_ESTIMADO_POPUP_PX <= monitor.derecha - MARGEN_BORDE_MONITOR_PX);
        assert_eq!(
            y_borde,
            992 - ALTO_ESTIMADO_POPUP_PX - SEPARACION_VERTICAL_TEXTO_PX
        );
    }
}
