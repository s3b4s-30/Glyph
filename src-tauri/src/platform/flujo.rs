//! Procesador de flujo de escritura que conecta los eventos ligeros del hook
//! (`EventoTeclado`) con `core::MotorAutocorreccion` y `InyectorTexto`.
//!
//! Vive fuera del hilo del hook del sistema operativo para que toda consulta a
//! SymSpell, SQLite e inyección de texto se ejecute sin añadir jamás latencia
//! al callback nativo de teclado.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::core::{
    DecisionEspacio, ErrorNucleo, ModoSugerenciaTab, MotorAutocorreccion, SugerenciaTab,
};

use super::{ErrorPlataforma, EventoTeclado, InyectorTexto};

const LONGITUD_MAXIMA_BUFER_PALABRA: usize = 64;

/// Instrucción visual resultante tras procesar un evento de teclado.
#[derive(Debug, Clone, PartialEq)]
pub enum ActualizacionPopup {
    /// El estado visual del mini-popup no requiere cambios ni está activo.
    SinCambios,
    /// La palabra sugerida no cambió, pero el cursor avanzó y conviene reubicar la píldora sin reemitir IPC.
    Reubicar,
    /// Mostrar o actualizar la sugerencia única aceptable con `Tab`.
    Mostrar(SugerenciaTab),
    /// Ocultar de inmediato el mini-popup.
    Ocultar,
}

/// Errores combinados durante el procesamiento de un evento de escritura.
#[derive(Debug, thiserror::Error)]
pub enum ErrorFlujoTeclado {
    #[error(transparent)]
    Nucleo(#[from] ErrorNucleo),

    #[error(transparent)]
    Plataforma(#[from] ErrorPlataforma),
}

/// Ensambla el búfer de escritura en curso, coordina reemplazos e inyecciones y
/// sincroniza de forma atómica (`AtomicBool`) si `Tab` debe interceptarse.
pub struct ProcesadorFlujoTeclado {
    bufer_actual: String,
    sugerencia_visible: Option<SugerenciaTab>,
    bandera_tab_activa: Arc<AtomicBool>,
    rastro_correccion: Option<String>,
    tras_punto_pegado: bool,
    excluir_token_pegado: bool,
}

impl ProcesadorFlujoTeclado {
    #[must_use]
    pub fn nuevo(bandera_tab_activa: Arc<AtomicBool>) -> Self {
        bandera_tab_activa.store(false, Ordering::Release);
        Self {
            bufer_actual: String::with_capacity(24),
            sugerencia_visible: None,
            bandera_tab_activa,
            rastro_correccion: None,
            tras_punto_pegado: false,
            excluir_token_pegado: false,
        }
    }

    #[must_use]
    pub fn bufer_actual(&self) -> &str {
        &self.bufer_actual
    }

    #[must_use]
    pub const fn sugerencia_visible(&self) -> Option<&SugerenciaTab> {
        self.sugerencia_visible.as_ref()
    }

    /// Procesa un único `EventoTeclado` coordinando el motor lingüístico y el inyector nativo.
    pub fn procesar_evento(
        &mut self,
        evento: EventoTeclado,
        motor: &mut MotorAutocorreccion,
        inyector: &dyn InyectorTexto,
    ) -> Result<ActualizacionPopup, ErrorFlujoTeclado> {
        match evento {
            EventoTeclado::Caracter(c) => {
                self.rastro_correccion = None;
                if self.bufer_actual.is_empty() && self.tras_punto_pegado {
                    self.excluir_token_pegado = true;
                }
                self.tras_punto_pegado = false;

                if self.bufer_actual.chars().count() < LONGITUD_MAXIMA_BUFER_PALABRA {
                    self.bufer_actual.push(c);
                }
                if self.excluir_token_pegado || motor.esta_esperando_palabra_elegida() {
                    return Ok(self.actualizar_sugerencia(None));
                }
                let nueva = motor.sugerir_tab(&self.bufer_actual)?;
                Ok(self.actualizar_sugerencia(nueva))
            }

            EventoTeclado::Espacio => {
                self.tras_punto_pegado = false;
                if self.excluir_token_pegado {
                    self.excluir_token_pegado = false;
                    self.rastro_correccion = None;
                    self.bufer_actual.clear();
                    motor.reiniciar_contexto()?;
                    return Ok(self.actualizar_sugerencia(None));
                }

                if self.bufer_actual.is_empty() {
                    if let Some(rastro) = &mut self.rastro_correccion {
                        rastro.push(' ');
                    }
                    let prediccion = motor.sugerir_tab("")?;
                    return Ok(self.actualizar_sugerencia(prediccion));
                }

                self.rastro_correccion = None;
                let palabra = std::mem::take(&mut self.bufer_actual);
                let resultado = motor.procesar_espacio(&palabra)?;

                if let DecisionEspacio::Reemplazar {
                    original,
                    correccion,
                    ..
                } = resultado.decision
                {
                    // Solo borramos desde el primer carácter que difiere (+ 1 por el espacio físico),
                    // reduciendo al mínimo las pulsaciones simuladas y evitando parpadeo en palabras largas.
                    let prefijo_comun = caracteres_prefijo_comun_exacto(&original, &correccion);
                    let letras_origen_restantes =
                        original.chars().count().saturating_sub(prefijo_comun);
                    let sufijo_correccion: String =
                        correccion.chars().skip(prefijo_comun).collect();

                    let total_a_borrar = letras_origen_restantes + 1;
                    let texto_a_insertar = format!("{sufijo_correccion} ");
                    inyector.reemplazar_palabra(total_a_borrar, &texto_a_insertar)?;
                    self.rastro_correccion = Some(format!("{correccion} "));
                }

                let prediccion_siguiente = motor.sugerir_tab("")?;
                Ok(self.actualizar_sugerencia(prediccion_siguiente))
            }

            EventoTeclado::DelimitadorPuntuacion(signo) => {
                if self.excluir_token_pegado {
                    self.bufer_actual.clear();
                    self.excluir_token_pegado = false;
                    self.rastro_correccion = None;
                    self.tras_punto_pegado = matches!(signo, '.' | ':');
                    motor.reiniciar_contexto()?;
                    return Ok(self.actualizar_sugerencia(None));
                }

                if !self.bufer_actual.is_empty() {
                    let palabra = std::mem::take(&mut self.bufer_actual);
                    let resultado = motor.procesar_espacio(&palabra)?;

                    if let DecisionEspacio::Reemplazar {
                        original,
                        correccion,
                        ..
                    } = resultado.decision
                    {
                        let prefijo_comun = caracteres_prefijo_comun_exacto(&original, &correccion);
                        let letras_origen_restantes =
                            original.chars().count().saturating_sub(prefijo_comun);
                        let sufijo_correccion: String =
                            correccion.chars().skip(prefijo_comun).collect();

                        let total_a_borrar = letras_origen_restantes + 1;
                        let texto_a_insertar = format!("{sufijo_correccion}{signo}");
                        inyector.reemplazar_palabra(total_a_borrar, &texto_a_insertar)?;
                        self.rastro_correccion = Some(format!("{correccion}{signo}"));
                    } else {
                        self.rastro_correccion = None;
                    }
                } else {
                    self.rastro_correccion = None;
                }

                self.tras_punto_pegado = matches!(signo, '.' | ':');
                motor.cortar_cadena_bigrama();
                Ok(self.actualizar_sugerencia(None))
            }

            EventoTeclado::Retroceso => {
                self.tras_punto_pegado = false;
                if !self.bufer_actual.is_empty() {
                    self.bufer_actual.pop();
                    if self.bufer_actual.is_empty() {
                        self.excluir_token_pegado = false;
                        return Ok(self.actualizar_sugerencia(None));
                    }
                    if self.excluir_token_pegado || motor.esta_esperando_palabra_elegida() {
                        return Ok(self.actualizar_sugerencia(None));
                    }
                    let sugerencia = motor.sugerir_tab(&self.bufer_actual)?;
                    return Ok(self.actualizar_sugerencia(sugerencia));
                }

                self.excluir_token_pegado = false;
                if let Some(mut rastro) = self.rastro_correccion.take() {
                    let _ = motor.notificar_borrado_post_correccion()?;
                    rastro.pop();
                    if rastro
                        .chars()
                        .last()
                        .is_some_and(|u| !u.is_alphabetic() && u != '-')
                    {
                        self.rastro_correccion = Some(rastro);
                    } else if !rastro.is_empty() {
                        self.bufer_actual = rastro;
                    }
                }

                Ok(self.actualizar_sugerencia(None))
            }

            EventoTeclado::Suprimir => {
                self.tras_punto_pegado = false;
                self.excluir_token_pegado = false;
                if self.rastro_correccion.take().is_some() {
                    let _ = motor.notificar_borrado_post_correccion()?;
                }
                self.bufer_actual.clear();
                Ok(self.actualizar_sugerencia(None))
            }

            EventoTeclado::DeshacerAtajo => {
                self.tras_punto_pegado = false;
                self.excluir_token_pegado = false;
                self.rastro_correccion = None;
                self.bufer_actual.clear();
                let _ = motor.notificar_deshacer_atajo()?;
                Ok(self.actualizar_sugerencia(None))
            }

            EventoTeclado::AceptarSugerenciaTab => {
                self.tras_punto_pegado = false;
                self.excluir_token_pegado = false;
                self.rastro_correccion = None;
                let Some(sugerencia) = self.sugerencia_visible.take() else {
                    self.bandera_tab_activa.store(false, Ordering::Release);
                    return Ok(ActualizacionPopup::Ocultar);
                };
                self.bandera_tab_activa.store(false, Ordering::Release);

                match sugerencia.modo {
                    ModoSugerenciaTab::CompletadoPalabraActual => {
                        let escrito = std::mem::take(&mut self.bufer_actual);
                        let prefijo_comun =
                            caracteres_prefijo_comun_exacto(&escrito, &sugerencia.texto);
                        let borrar = escrito.chars().count().saturating_sub(prefijo_comun);
                        let sufijo: String =
                            sugerencia.texto.chars().skip(prefijo_comun).collect();
                        let salida = format!("{sufijo} ");

                        if borrar == 0 {
                            inyector.insertar_texto(&salida)?;
                        } else {
                            inyector.reemplazar_palabra(borrar, &salida)?;
                        }
                    }
                    ModoSugerenciaTab::PrediccionSiguientePalabra => {
                        self.bufer_actual.clear();
                        inyector.insertar_texto(&format!("{} ", sugerencia.texto))?;
                    }
                }

                motor.confirmar_sugerencia_tab(&sugerencia)?;
                let siguiente = motor.sugerir_tab("")?;
                Ok(self.actualizar_sugerencia(siguiente))
            }

            EventoTeclado::CancelarPopupEsc => {
                Ok(self.actualizar_sugerencia(None))
            }

            EventoTeclado::CambioContexto => {
                self.tras_punto_pegado = false;
                self.excluir_token_pegado = false;
                self.rastro_correccion = None;
                self.bufer_actual.clear();
                motor.reiniciar_contexto()?;
                Ok(self.actualizar_sugerencia(None))
            }
        }
    }

    fn actualizar_sugerencia(&mut self, nueva: Option<SugerenciaTab>) -> ActualizacionPopup {
        let activa = nueva.is_some();
        self.bandera_tab_activa.store(activa, Ordering::Release);

        let misma_presentacion = match (&self.sugerencia_visible, &nueva) {
            (None, None) => true,
            (Some(actual), Some(entrante)) => {
                actual.texto == entrante.texto && actual.modo == entrante.modo
            }
            _ => false,
        };

        self.sugerencia_visible.clone_from(&nueva);

        if misma_presentacion {
            return if activa {
                ActualizacionPopup::Reubicar
            } else {
                ActualizacionPopup::SinCambios
            };
        }

        match nueva {
            Some(sugerencia) => ActualizacionPopup::Mostrar(sugerencia),
            None => ActualizacionPopup::Ocultar,
        }
    }
}

fn caracteres_prefijo_comun_exacto(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(ca, cb)| ca == cb)
        .count()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::core::{AlmacenSqlite, ConfiguracionDecision, ConfiguracionSymSpell};
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct InyectorGrabador {
        operaciones: Mutex<Vec<(usize, String)>>,
    }

    impl InyectorGrabador {
        fn historial(&self) -> Vec<(usize, String)> {
            self.operaciones.lock().expect("mutex de prueba").clone()
        }
    }

    impl InyectorTexto for InyectorGrabador {
        fn reemplazar_palabra(
            &self,
            caracteres_a_borrar: usize,
            reemplazo: &str,
        ) -> Result<(), ErrorPlataforma> {
            self.operaciones
                .lock()
                .expect("mutex de prueba")
                .push((caracteres_a_borrar, reemplazo.to_string()));
            Ok(())
        }

        fn insertar_texto(&self, texto: &str) -> Result<(), ErrorPlataforma> {
            self.operaciones
                .lock()
                .expect("mutex de prueba")
                .push((0, texto.to_string()));
            Ok(())
        }
    }

    fn crear_motor_flujo() -> MotorAutocorreccion {
        let almacen = AlmacenSqlite::abrir_en_memoria().expect("SQLite en memoria");
        MotorAutocorreccion::nuevo(
            almacen,
            ConfiguracionSymSpell::default(),
            ConfiguracionDecision::default(),
            [
                ("hola", 50_000),
                ("habla", 18_000),
                ("muchas", 30_000),
                ("murciélago", 4_000),
            ],
        )
        .expect("motor listo")
    }

    #[test]
    fn flujo_completo_autocorrije_en_espacio_y_sincroniza_bandera_atomica_tab() {
        let mut motor = crear_motor_flujo();
        let bandera = Arc::new(AtomicBool::new(false));
        let mut procesador = ProcesadorFlujoTeclado::nuevo(Arc::clone(&bandera));
        let inyector = InyectorGrabador::default();

        // 1. Escribir "hpla" + Espacio -> reemplaza 5 caracteres ("hpla ") por "hola "
        for c in ['h', 'p', 'l', 'a'] {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("procesar carácter");
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("procesar espacio");

        assert_eq!(inyector.historial(), vec![(4, "ola ".to_string())]);

        // 2. Escribir "much" -> debe activar AtomicBool para Tab ("muchas") e inyectar solo el sufijo "as "
        for c in ['m', 'u', 'c', 'h'] {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("procesar prefijo");
        }
        assert!(bandera.load(Ordering::Acquire));

        procesador
            .procesar_evento(EventoTeclado::AceptarSugerenciaTab, &mut motor, &inyector)
            .expect("aceptar con Tab");
        assert!(!bandera.load(Ordering::Acquire));

        // 3. Escribir "murcie" + Tab -> conserva "murci" intacto y solo reemplaza 'e' por "élago "
        for c in ['m', 'u', 'r', 'c', 'i', 'e'] {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("procesar murcie");
        }
        assert!(bandera.load(Ordering::Acquire));

        procesador
            .procesar_evento(EventoTeclado::AceptarSugerenciaTab, &mut motor, &inyector)
            .expect("aceptar murciélago");

        assert_eq!(
            inyector.historial(),
            vec![
                (4, "ola ".to_string()),
                (0, "as ".to_string()),
                (1, "élago ".to_string()),
            ]
        );
    }

    #[test]
    fn flujo_detecta_borrado_post_correccion_y_aprende_reemplazo_del_usuario() {
        let mut motor = crear_motor_flujo();
        let bandera = Arc::new(AtomicBool::new(false));
        let mut procesador = ProcesadorFlujoTeclado::nuevo(bandera);
        let inyector = InyectorGrabador::default();

        // 1. Escribir "habia " -> Glyph corrige a "habla "
        for c in ['h', 'a', 'b', 'i', 'a'] {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("carácter");
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("espacio");

        // 2. El usuario borra los 6 caracteres de "habla " con Retroceso y escribe "había "
        for _ in 0..6 {
            procesador
                .procesar_evento(EventoTeclado::Retroceso, &mut motor, &inyector)
                .expect("retroceso");
        }
        for c in ['h', 'a', 'b', 'í', 'a'] {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("reescritura");
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("confirmar había");

        // 3. Al volver a escribir "habia ", ahora inyecta "había " aprendido automáticamente
        for c in ['h', 'a', 'b', 'i', 'a'] {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("repetir");
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("espacio aprendido");

        assert_eq!(
            inyector.historial(),
            vec![(3, "la ".to_string()), (3, "ía ".to_string())]
        );
    }

    #[test]
    fn flujo_autocorrije_en_coma_y_punto_pero_respeta_extensiones_pegadas() {
        let almacen = AlmacenSqlite::abrir_en_memoria().expect("SQLite en memoria");
        let mut motor = MotorAutocorreccion::nuevo(
            almacen,
            ConfiguracionSymSpell::default(),
            ConfiguracionDecision::default(),
            [
                ("difícil", 24_000),
                ("fácil", 28_000),
                ("es", 95_000),
                ("con", 90_000),
            ],
        )
        .expect("motor");

        let bandera = Arc::new(AtomicBool::new(false));
        let mut procesador = ProcesadorFlujoTeclado::nuevo(bandera);
        let inyector = InyectorGrabador::default();

        // 1. "dificil," -> reemplaza "icil," (5 chars) por "ícil,"
        for c in "dificil".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("letra");
        }
        procesador
            .procesar_evento(EventoTeclado::DelimitadorPuntuacion(','), &mut motor, &inyector)
            .expect("coma");
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("espacio tras coma");

        // 2. "facil." -> reemplaza "acil." (5 chars) por "ácil."
        for c in "facil".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("letra");
        }
        procesador
            .procesar_evento(EventoTeclado::DelimitadorPuntuacion('.'), &mut motor, &inyector)
            .expect("punto");
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("espacio tras punto");

        // 3. "main.rs " y "sitio.com " -> tras '.' sin espacio NO debe autocorregir "rs" -> "es" ni "com" -> "con"
        for c in "main".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("main");
        }
        procesador
            .procesar_evento(EventoTeclado::DelimitadorPuntuacion('.'), &mut motor, &inyector)
            .expect("punto archivo");
        for c in "rs".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("extensión rs");
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("espacio tras extensión");

        assert_eq!(
            inyector.historial(),
            vec![(5, "ícil,".to_string()), (5, "ácil.".to_string())]
        );
    }

    #[test]
    fn flujo_aprende_con_borrado_parcial_humano_y_protege_identificadores_tecnicos() {
        let almacen = AlmacenSqlite::abrir_en_memoria().expect("SQLite en memoria");
        let mut motor = MotorAutocorreccion::nuevo(
            almacen,
            ConfiguracionSymSpell::default(),
            ConfiguracionDecision::default(),
            [
                ("voy", 40_000),
                ("habla", 22_000),
                ("arroz", 25_000),
                ("más", 80_000),
                ("funciona", 35_000),
                ("fácil", 30_000),
            ],
        )
        .expect("motor");

        let bandera = Arc::new(AtomicBool::new(false));
        let mut procesador = ProcesadorFlujoTeclado::nuevo(Arc::clone(&bandera));
        let inyector = InyectorGrabador::default();

        // 1. Escribir "voy habia ": "voy" confirmado + "habia " se corrige a "habla "
        for c in "voy".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("voy");
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("espacio voy");

        for c in "habia".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("habia");
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("espacio habia");

        // 2. Borrado PARCIAL humano: el usuario solo pulsa Backspace 3 veces (borra ' ', 'a', 'l'),
        // dejando "hab" en pantalla, y teclea "ia " para restaurar su palabra "habia"
        for _ in 0..3 {
            procesador
                .procesar_evento(EventoTeclado::Retroceso, &mut motor, &inyector)
                .expect("retroceso parcial");
        }
        assert_eq!(procesador.bufer_actual(), "hab");

        for c in ['i', 'a'] {
            let popup = procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("reescribir ia");
            assert_eq!(popup, ActualizacionPopup::SinCambios);
        }
        procesador
            .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
            .expect("confirmar habia completa");

        // Verificar que aprendió "habia" completa (y NO el fragmento corrupto "ia") ni contaminó bigramas con "habla"
        let bigrama_voy = motor
            .almacen()
            .obtener_candidatas_bigrama("voy", 5)
            .expect("bigramas");
        assert_eq!(bigrama_voy.len(), 1);
        assert_eq!(bigrama_voy[0].palabra, "habia");

        // 3. Escribir código / unidades ("mi_aroz ", "100ms ", "dev@aroz.io ") -> 0 reemplazos invasivos
        for token_tecnico in ["mi_aroz", "100ms", "dev@aroz"] {
            for c in token_tecnico.chars() {
                procesador
                    .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                    .expect("token técnico");
            }
            procesador
                .procesar_evento(EventoTeclado::Espacio, &mut motor, &inyector)
                .expect("espacio técnico");
        }

        // 4. Signos de interrogación y exclamación ("¿funbciona?" y "¡facil!") + descarte con Esc
        procesador
            .procesar_evento(EventoTeclado::DelimitadorPuntuacion('¿'), &mut motor, &inyector)
            .expect("apertura ¿");
        for c in "funbciona".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("funbciona");
        }
        procesador
            .procesar_evento(EventoTeclado::DelimitadorPuntuacion('?'), &mut motor, &inyector)
            .expect("cierre ?");

        procesador
            .procesar_evento(EventoTeclado::DelimitadorPuntuacion('¡'), &mut motor, &inyector)
            .expect("apertura ¡");
        for c in "facil".chars() {
            procesador
                .procesar_evento(EventoTeclado::Caracter(c), &mut motor, &inyector)
                .expect("facil");
        }
        let _ = procesador
            .procesar_evento(EventoTeclado::CancelarPopupEsc, &mut motor, &inyector)
            .expect("Esc oculta popup sin borrar palabra");
        assert!(!bandera.load(Ordering::Acquire));
        procesador
            .procesar_evento(EventoTeclado::DelimitadorPuntuacion('!'), &mut motor, &inyector)
            .expect("cierre !");

        assert_eq!(
            inyector.historial(),
            vec![
                (3, "la ".to_string()),
                (7, "ciona?".to_string()),
                (5, "ácil!".to_string()),
            ]
        );
    }
}

#[cfg(test)]
mod pruebas_deduplicacion_ipc {
    use super::*;
    use crate::core::{AlmacenSqlite, ConfiguracionDecision, ConfiguracionSymSpell};

    struct InyectorNulo;
    impl InyectorTexto for InyectorNulo {
        fn reemplazar_palabra(&self, _: usize, _: &str) -> Result<(), ErrorPlataforma> {
            Ok(())
        }
        fn insertar_texto(&self, _: &str) -> Result<(), ErrorPlataforma> {
            Ok(())
        }
    }

    #[test]
    fn evita_reemitir_eventos_ipc_cuando_la_sugerencia_tab_no_cambia() {
        let almacen = AlmacenSqlite::abrir_en_memoria().expect("SQLite en memoria");
        let mut motor = MotorAutocorreccion::nuevo(
            almacen,
            ConfiguracionSymSpell::default(),
            ConfiguracionDecision::default(),
            [("murciélago", 8_000)],
        )
        .expect("motor");

        let bandera = Arc::new(AtomicBool::new(false));
        let mut procesador = ProcesadorFlujoTeclado::nuevo(bandera);
        let inyector = InyectorNulo;

        // "mu" -> primera vez que aparece "murciélago": emite Mostrar
        let _ = procesador
            .procesar_evento(EventoTeclado::Caracter('m'), &mut motor, &inyector)
            .expect("m");
        let r_mu = procesador
            .procesar_evento(EventoTeclado::Caracter('u'), &mut motor, &inyector)
            .expect("u");
        assert!(matches!(r_mu, ActualizacionPopup::Mostrar(_)));

        // "mur", "murc", "murci" siguen apuntando a la misma palabra "murciélago": solo Reubicar (0 IPC extra)
        for letra in ['r', 'c', 'i'] {
            let actualizacion = procesador
                .procesar_evento(EventoTeclado::Caracter(letra), &mut motor, &inyector)
                .expect("letra intermedia");
            assert_eq!(actualizacion, ActualizacionPopup::Reubicar);
        }
    }
}
