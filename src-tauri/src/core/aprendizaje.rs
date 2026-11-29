//! Motor adaptativo de escritura que coordina `IndiceSymSpell`, `MotorDecision`
//! y `AlmacenSqlite` en una sola máquina de estados determinista.
//!
//! Resuelve el ciclo completo de escritura y aprendizaje local de Glyph:
//! 1. Evalúa `Espacio` (autocorrección de alta confianza sin ambigüedad).
//! 2. Detecta si inmediatamente después de una autocorrección el usuario deshace
//!    (`Ctrl+Z` / `Cmd+Z`) o borra (`Backspace` / `Delete`) para escribir otra
//!    palabra, registrando el par `(palabra_escrita -> palabra_elegida_final)`.
//! 3. Alimenta y consulta bigramas `(palabra_anterior -> palabra_actual)` para
//!    ofrecer una única sugerencia discreta con `Tab`.
//! 4. Sincroniza exportaciones e importaciones (`.json`, semillas y `.sqlite`)
//!    con el índice en memoria sin reiniciar el proceso.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::almacen_sqlite::{
    AlmacenSqlite, ModoImportacion, PaqueteConocimiento, ResumenImportacion,
};
use super::decision::{
    ConfiguracionDecision, DecisionEspacio, ModoSugerenciaTab, MotivoNoModificar, MotorDecision,
    SugerenciaTab,
};
use super::error::ErrorNucleo;
use super::symspell::{ConfiguracionSymSpell, IndiceSymSpell};

const LIMITE_CANDIDATAS_BIGRAMA: usize = 8;

/// Evento de aprendizaje registrado cuando el usuario corrige a Glyph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventoAprendizaje {
    /// El usuario restauró su palabra original (`A -> A`), incorporándola a su léxico personal.
    PalabraPersonalAprendida {
        palabra: String,
        correccion_inhibida: String,
    },
    /// El usuario sustituyó la corrección de Glyph por otra palabra (`A -> C`).
    ReemplazoPreferidoAprendido {
        palabra_escrita: String,
        palabra_elegida: String,
        correccion_inhibida: String,
    },
}

/// Resultado enriquecido al procesar la tecla `Espacio` en una sesión viva.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoEspacio {
    pub decision: DecisionEspacio,
    pub aprendizaje_aplicado: Option<EventoAprendizaje>,
}

#[derive(Debug, Clone)]
enum EstadoPostCorreccion {
    SinCorreccionPendiente,
    RecienCorregida {
        palabra_escrita_original: String,
        correccion_aplicada: String,
        palabra_contexto_previa: Option<String>,
    },
    EsperandoPalabraElegida {
        palabra_escrita_original: String,
        correccion_rechazada: String,
        palabra_contexto_previa: Option<String>,
    },
}

/// Coordinador central del núcleo puro (`core/`) de Glyph.
#[derive(Debug)]
pub struct MotorAutocorreccion {
    almacen: AlmacenSqlite,
    configuracion_symspell: ConfiguracionSymSpell,
    lexico_base: Vec<(String, u64)>,
    indice: IndiceSymSpell,
    decision: MotorDecision,
    estado_post_correccion: EstadoPostCorreccion,
    ultima_palabra_confirmada: Option<String>,
}

impl MotorAutocorreccion {
    /// Construye el motor uniendo un `AlmacenSqlite`, configuraciones y un léxico general base.
    pub fn nuevo<'a, I>(
        almacen: AlmacenSqlite,
        configuracion_symspell: ConfiguracionSymSpell,
        configuracion_decision: ConfiguracionDecision,
        lexico_base: I,
    ) -> Result<Self, ErrorNucleo>
    where
        I: IntoIterator<Item = (&'a str, u64)>,
    {
        let decision = MotorDecision::nuevo(configuracion_decision)?;
        let pares_base: Vec<(String, u64)> = lexico_base
            .into_iter()
            .map(|(p, f)| (p.to_string(), f))
            .collect();

        let indice = IndiceSymSpell::nuevo(configuracion_symspell)?;

        let mut motor = Self {
            almacen,
            configuracion_symspell,
            lexico_base: pares_base,
            indice,
            decision,
            estado_post_correccion: EstadoPostCorreccion::SinCorreccionPendiente,
            ultima_palabra_confirmada: None,
        };

        motor.reconstruir_indice_memoria()?;
        Ok(motor)
    }

    /// Reconstruye el índice en memoria combinando el léxico general con todo lo
    /// aprendido en SQLite (diccionario personal, reemplazos y rechazos).
    pub fn reconstruir_indice_memoria(&mut self) -> Result<(), ErrorNucleo> {
        let mut nuevo_indice = IndiceSymSpell::nuevo(self.configuracion_symspell)?;

        for (palabra, frecuencia) in &self.lexico_base {
            nuevo_indice.insertar_palabra(palabra, *frecuencia);
        }

        for entrada in self.almacen.obtener_diccionario_personal()? {
            nuevo_indice.insertar_palabra(&entrada.palabra, entrada.frecuencia);
        }

        for par in self.almacen.obtener_reemplazos_dominantes()? {
            nuevo_indice.registrar_reemplazo_aprendido(
                &par.palabra_escrita,
                &par.palabra_preferida,
                par.frecuencia,
            );
        }

        for rechazo in self.almacen.obtener_rechazos()? {
            nuevo_indice.registrar_rechazo_aprendido(
                &rechazo.palabra_escrita,
                &rechazo.correccion_rechazada,
            );
        }

        self.indice = nuevo_indice;
        Ok(())
    }

    #[must_use]
    pub const fn almacen(&self) -> &AlmacenSqlite {
        &self.almacen
    }

    #[must_use]
    pub const fn indice(&self) -> &IndiceSymSpell {
        &self.indice
    }

    /// Indica si el usuario acaba de revertir una corrección con `Backspace` y está escribiendo su opción manual.
    #[must_use]
    pub const fn esta_esperando_palabra_elegida(&self) -> bool {
        matches!(
            self.estado_post_correccion,
            EstadoPostCorreccion::EsperandoPalabraElegida { .. }
        )
    }

    /// Procesa la palabra recién terminada al presionar `Espacio`.
    ///
    /// - Si veníamos de un borrado posterior a una corrección (`EsperandoPalabraElegida`),
    ///   respeta sin tocar lo escrito por el usuario y aprende el par `(original -> elegida)`.
    /// - En flujo normal, consolida cualquier corrección anterior no deshecha, evalúa la
    ///   palabra actual y registra frecuencias y bigramas.
    pub fn procesar_espacio(&mut self, palabra_escrita: &str) -> Result<ResultadoEspacio, ErrorNucleo> {
        let limpia = palabra_escrita.trim();
        if limpia.is_empty() {
            return Ok(ResultadoEspacio {
                decision: DecisionEspacio::NoModificar {
                    motivo: MotivoNoModificar::TokenExcluido,
                },
                aprendizaje_aplicado: None,
            });
        }

        let estado_previo = std::mem::replace(
            &mut self.estado_post_correccion,
            EstadoPostCorreccion::SinCorreccionPendiente,
        );

        match estado_previo {
            EstadoPostCorreccion::EsperandoPalabraElegida {
                palabra_escrita_original,
                correccion_rechazada,
                palabra_contexto_previa,
            } => {
                let evento = self.consolidar_reemplazo_usuario(
                    &palabra_escrita_original,
                    limpia,
                    &correccion_rechazada,
                    palabra_contexto_previa.as_deref(),
                )?;

                return Ok(ResultadoEspacio {
                    decision: DecisionEspacio::NoModificar {
                        motivo: MotivoNoModificar::PalabraYaValida,
                    },
                    aprendizaje_aplicado: Some(evento),
                });
            }
            EstadoPostCorreccion::RecienCorregida {
                correccion_aplicada,
                palabra_contexto_previa,
                ..
            } => {
                // El usuario siguió escribiendo otra palabra sin deshacer: la corrección previa fue aceptada.
                self.registrar_palabra_confirmada(
                    &correccion_aplicada,
                    false,
                    palabra_contexto_previa.as_deref(),
                )?;
            }
            EstadoPostCorreccion::SinCorreccionPendiente => {}
        }

        let candidatas_bigrama = match self.ultima_palabra_confirmada.as_deref() {
            Some(anterior) => self
                .almacen
                .obtener_candidatas_bigrama(anterior, LIMITE_CANDIDATAS_BIGRAMA)?,
            None => Vec::new(),
        };

        let decision = self.indice.evaluar_palabra_espacio_contextual(
            &self.decision,
            limpia,
            &candidatas_bigrama,
        );

        match &decision {
            DecisionEspacio::Reemplazar {
                original,
                correccion,
                ..
            } => {
                let previa = self.ultima_palabra_confirmada.clone();
                self.ultima_palabra_confirmada = Some(a_minusculas(correccion));
                self.estado_post_correccion = EstadoPostCorreccion::RecienCorregida {
                    palabra_escrita_original: original.clone(),
                    correccion_aplicada: correccion.clone(),
                    palabra_contexto_previa: previa,
                };
            }
            DecisionEspacio::NoModificar { motivo } => {
                if *motivo == MotivoNoModificar::PalabraYaValida {
                    let previa = self.ultima_palabra_confirmada.clone();
                    self.registrar_palabra_confirmada(limpia, false, previa.as_deref())?;
                } else {
                    self.ultima_palabra_confirmada = None;
                }
            }
        }

        Ok(ResultadoEspacio {
            decision,
            aprendizaje_aplicado: None,
        })
    }

    /// Notifica que justo después de una autocorrección el usuario presionó `Backspace` o `Delete`
    /// para borrar o modificar la palabra corregida por Glyph.
    ///
    /// Devuelve `true` si había una autocorrección reciente activa que acaba de entrar en modo aprendizaje.
    pub fn notificar_borrado_post_correccion(&mut self) -> Result<bool, ErrorNucleo> {
        let estado_previo = std::mem::replace(
            &mut self.estado_post_correccion,
            EstadoPostCorreccion::SinCorreccionPendiente,
        );

        if let EstadoPostCorreccion::RecienCorregida {
            palabra_escrita_original,
            correccion_aplicada,
            palabra_contexto_previa,
        } = estado_previo
        {
            self.almacen
                .registrar_rechazo(&palabra_escrita_original, &correccion_aplicada, 1)?;
            self.indice
                .registrar_rechazo_aprendido(&palabra_escrita_original, &correccion_aplicada);

            self.ultima_palabra_confirmada.clone_from(&palabra_contexto_previa);
            self.estado_post_correccion = EstadoPostCorreccion::EsperandoPalabraElegida {
                palabra_escrita_original,
                correccion_rechazada: correccion_aplicada,
                palabra_contexto_previa,
            };
            return Ok(true);
        }

        self.estado_post_correccion = estado_previo;
        Ok(false)
    }

    /// Notifica que justo después de una autocorrección el usuario ejecutó `Ctrl+Z` o `Cmd+Z`,
    /// restaurando su palabra original en la aplicación activa.
    pub fn notificar_deshacer_atajo(&mut self) -> Result<Option<EventoAprendizaje>, ErrorNucleo> {
        let estado_previo = std::mem::replace(
            &mut self.estado_post_correccion,
            EstadoPostCorreccion::SinCorreccionPendiente,
        );

        if let EstadoPostCorreccion::RecienCorregida {
            palabra_escrita_original,
            correccion_aplicada,
            palabra_contexto_previa,
        } = estado_previo
        {
            self.almacen
                .registrar_rechazo(&palabra_escrita_original, &correccion_aplicada, 1)?;
            self.indice
                .registrar_rechazo_aprendido(&palabra_escrita_original, &correccion_aplicada);

            let evento = self.consolidar_reemplazo_usuario(
                &palabra_escrita_original,
                &palabra_escrita_original,
                &correccion_aplicada,
                palabra_contexto_previa.as_deref(),
            )?;

            return Ok(Some(evento));
        }

        self.estado_post_correccion = estado_previo;
        Ok(None)
    }

    /// Calcula como máximo UNA sugerencia para el mini-popup sin foco de `Tab`:
    /// - Si `prefijo_en_curso` no está vacío, sugiere completado de la palabra actual.
    /// - Si `prefijo_en_curso` está vacío (recién pulsado `Espacio`), predice la siguiente
    ///   palabra mediante bigramas aprendidos en SQLite.
    pub fn sugerir_tab(&self, prefijo_en_curso: &str) -> Result<Option<SugerenciaTab>, ErrorNucleo> {
        let limpio = prefijo_en_curso.trim();
        let candidatas_bigrama = match self.ultima_palabra_confirmada.as_deref() {
            Some(anterior) => self
                .almacen
                .obtener_candidatas_bigrama(anterior, LIMITE_CANDIDATAS_BIGRAMA)?,
            None => Vec::new(),
        };

        if !limpio.is_empty() {
            return Ok(self.indice.sugerir_completado_tab_contextual(
                &self.decision,
                limpio,
                &candidatas_bigrama,
            ));
        }

        if candidatas_bigrama.is_empty() {
            return Ok(None);
        }

        Ok(self.decision.evaluar_prediccion_tab(&candidatas_bigrama))
    }

    /// Registra que el usuario presionó `Tab` para aceptar la sugerencia activa del mini-popup.
    pub fn confirmar_sugerencia_tab(&mut self, sugerencia: &SugerenciaTab) -> Result<(), ErrorNucleo> {
        if let EstadoPostCorreccion::RecienCorregida {
            correccion_aplicada,
            palabra_contexto_previa,
            ..
        } = std::mem::replace(
            &mut self.estado_post_correccion,
            EstadoPostCorreccion::SinCorreccionPendiente,
        ) {
            self.registrar_palabra_confirmada(
                &correccion_aplicada,
                false,
                palabra_contexto_previa.as_deref(),
            )?;
        }

        let previa = match sugerencia.modo {
            ModoSugerenciaTab::PrediccionSiguientePalabra => self.ultima_palabra_confirmada.clone(),
            ModoSugerenciaTab::CompletadoPalabraActual => self.ultima_palabra_confirmada.clone(),
        };

        self.registrar_palabra_confirmada(&sugerencia.texto, false, previa.as_deref())
    }

    /// Limpia el contexto de escritura al cambiar de ventana, hacer clic con el ratón o pulsar `Esc`.
    pub fn reiniciar_contexto(&mut self) -> Result<(), ErrorNucleo> {
        if let EstadoPostCorreccion::RecienCorregida {
            correccion_aplicada,
            palabra_contexto_previa,
            ..
        } = std::mem::replace(
            &mut self.estado_post_correccion,
            EstadoPostCorreccion::SinCorreccionPendiente,
        ) {
            self.registrar_palabra_confirmada(
                &correccion_aplicada,
                false,
                palabra_contexto_previa.as_deref(),
            )?;
        }
        self.ultima_palabra_confirmada = None;
        Ok(())
    }

    /// Corta la predicción de bigramas tras un signo de puntuación (`,`, `.`, `;`, `:`)
    /// conservando intacta la ventana de rechazo si la palabra previa acaba de autocorregirse.
    pub fn cortar_cadena_bigrama(&mut self) {
        self.ultima_palabra_confirmada = None;
    }

    /// Exporta todo el conocimiento aprendido a JSON.
    pub fn exportar_json(&self) -> Result<String, ErrorNucleo> {
        self.almacen.exportar_json()
    }

    /// Exporta todo el conocimiento aprendido a un archivo `.json` en disco.
    pub fn exportar_archivo_json(&self, ruta: impl AsRef<Path>) -> Result<(), ErrorNucleo> {
        self.almacen.exportar_archivo_json(ruta)
    }

    /// Exporta una copia íntegra de la base de datos hacia un archivo `.sqlite`.
    pub fn exportar_archivo_sqlite(&self, ruta: impl AsRef<Path>) -> Result<(), ErrorNucleo> {
        self.almacen.exportar_archivo_sqlite(ruta)
    }

    /// Importa un paquete en memoria (o semilla) y actualiza al instante `IndiceSymSpell`.
    pub fn importar_paquete(
        &mut self,
        paquete: &PaqueteConocimiento,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        let resumen = self.almacen.importar_paquete(paquete, modo)?;
        self.reconstruir_indice_memoria()?;
        Ok(resumen)
    }

    /// Importa conocimiento o archivo semilla desde texto JSON y sincroniza el índice en vivo.
    pub fn importar_json(
        &mut self,
        contenido_json: &str,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        let resumen = self.almacen.importar_json(contenido_json, modo)?;
        self.reconstruir_indice_memoria()?;
        Ok(resumen)
    }

    /// Importa conocimiento o archivo semilla (`*-seed.json`) desde disco y sincroniza el índice.
    pub fn importar_archivo_json(
        &mut self,
        ruta: impl AsRef<Path>,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        let resumen = self.almacen.importar_archivo_json(ruta, modo)?;
        self.reconstruir_indice_memoria()?;
        Ok(resumen)
    }

    /// Importa o fusiona una base `.sqlite` externa y sincroniza el índice en vivo.
    pub fn importar_archivo_sqlite(
        &mut self,
        ruta: impl AsRef<Path>,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        let resumen = self.almacen.importar_archivo_sqlite(ruta, modo)?;
        self.reconstruir_indice_memoria()?;
        Ok(resumen)
    }

    fn consolidar_reemplazo_usuario(
        &mut self,
        palabra_escrita_original: &str,
        palabra_elegida_final: &str,
        correccion_inhibida: &str,
        palabra_contexto_previa: Option<&str>,
    ) -> Result<EventoAprendizaje, ErrorNucleo> {
        let origen_min = a_minusculas(palabra_escrita_original);
        let elegida_min = a_minusculas(palabra_elegida_final);
        let inhibida_min = a_minusculas(correccion_inhibida);

        let evento = if origen_min == elegida_min {
            self.almacen.registrar_uso_palabra(&elegida_min, 2, true)?;
            self.indice.insertar_palabra(&elegida_min, 2);
            EventoAprendizaje::PalabraPersonalAprendida {
                palabra: elegida_min.clone(),
                correccion_inhibida: inhibida_min,
            }
        } else {
            self.almacen
                .registrar_reemplazo(&origen_min, &elegida_min, 2)?;
            self.indice
                .registrar_reemplazo_aprendido(&origen_min, &elegida_min, 2);
            EventoAprendizaje::ReemplazoPreferidoAprendido {
                palabra_escrita: origen_min,
                palabra_elegida: elegida_min.clone(),
                correccion_inhibida: inhibida_min,
            }
        };

        if let Some(previa) = palabra_contexto_previa {
            self.almacen.registrar_bigrama(previa, &elegida_min, 1)?;
        }
        self.ultima_palabra_confirmada = Some(elegida_min);

        Ok(evento)
    }

    fn registrar_palabra_confirmada(
        &mut self,
        palabra: &str,
        es_personal: bool,
        palabra_anterior: Option<&str>,
    ) -> Result<(), ErrorNucleo> {
        let palabra_min = a_minusculas(palabra);
        if palabra_min.is_empty() {
            return Ok(());
        }

        self.almacen
            .registrar_uso_palabra(&palabra_min, 1, es_personal)?;
        self.indice.insertar_palabra(&palabra_min, 1);

        if let Some(anterior) = palabra_anterior {
            if !anterior.is_empty() {
                self.almacen.registrar_bigrama(anterior, &palabra_min, 1)?;
            }
        }

        self.ultima_palabra_confirmada = Some(palabra_min);
        Ok(())
    }
}

fn a_minusculas(texto: &str) -> String {
    texto.trim().chars().flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn crear_motor_prueba() -> MotorAutocorreccion {
        let almacen = AlmacenSqlite::abrir_en_memoria().expect("SQLite en memoria");
        MotorAutocorreccion::nuevo(
            almacen,
            ConfiguracionSymSpell::default(),
            ConfiguracionDecision::default(),
            [
                ("hola", 50_000),
                ("habla", 18_000),
                ("gracias", 30_000),
                ("muchas", 32_000),
                ("élitros", 1_500),
                ("canción", 20_000),
            ],
        )
        .expect("motor inicializado")
    }

    #[test]
    fn aprende_reemplazo_preferido_cuando_usuario_borra_correccion_y_escribe_otra() {
        let mut motor = crear_motor_prueba();

        // 1. El usuario escribe "habia"; en el léxico inicial solo existe "habla", así que Glyph corrige.
        let primer_intento = motor.procesar_espacio("habia").expect("procesar espacio");
        assert!(matches!(
            primer_intento.decision,
            DecisionEspacio::Reemplazar { ref correccion, .. } if correccion == "habla"
        ));

        // 2. El usuario presiona Backspace inmediatamente para borrar "habla" y escribe "había".
        assert!(motor
            .notificar_borrado_post_correccion()
            .expect("notificar borrado"));

        let confirmacion_manual = motor.procesar_espacio("había").expect("confirmar había");
        assert_eq!(
            confirmacion_manual.aprendizaje_aplicado,
            Some(EventoAprendizaje::ReemplazoPreferidoAprendido {
                palabra_escrita: "habia".to_string(),
                palabra_elegida: "había".to_string(),
                correccion_inhibida: "habla".to_string(),
            })
        );

        // 3. La próxima vez que el usuario escribe "Habia", Glyph la reemplaza por "Había" (confianza 1.0).
        let siguiente_vez = motor.procesar_espacio("Habia").expect("evaluar Habia");
        match siguiente_vez.decision {
            DecisionEspacio::Reemplazar {
                correccion,
                confianza,
                ..
            } => {
                assert_eq!(correccion, "Había");
                assert!((confianza - 1.0).abs() < 1e-6);
            }
            otra => panic!("se esperaba reemplazo aprendido 'Había', se obtuvo: {otra:?}"),
        }
    }

    #[test]
    fn aprende_palabra_propia_cuando_usuario_deshace_con_ctrl_z() {
        let mut motor = crear_motor_prueba();

        // 1. El usuario escribe "elitros" sin tilde y Glyph la corrige a "élitros".
        let res = motor.procesar_espacio("elitros").expect("procesar");
        assert!(matches!(res.decision, DecisionEspacio::Reemplazar { .. }));

        // 2. El usuario presiona Ctrl+Z / Cmd+Z porque quería conservar exactamente "elitros".
        let evento = motor
            .notificar_deshacer_atajo()
            .expect("notificar deshacer")
            .expect("evento de aprendizaje");

        assert_eq!(
            evento,
            EventoAprendizaje::PalabraPersonalAprendida {
                palabra: "elitros".to_string(),
                correccion_inhibida: "élitros".to_string(),
            }
        );

        // 3. Al volver a escribir "elitros", Glyph respeta la palabra aprendida y ya no la toca.
        let repeticion = motor.procesar_espacio("elitros").expect("repetir palabra");
        assert_eq!(
            repeticion.decision,
            DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::PalabraYaValida
            }
        );
    }

    #[test]
    fn aprende_bigramas_y_predice_siguiente_palabra_unica_con_tab() {
        let mut motor = crear_motor_prueba();

        // El usuario escribe varias veces la secuencia natural "muchas gracias".
        for _ in 0..3 {
            motor.procesar_espacio("muchas").expect("muchas");
            motor.procesar_espacio("gracias").expect("gracias");
            motor.reiniciar_contexto().expect("cerrar frase");
        }

        // Ahora escribe "muchas " y con el búfer vacío se solicita sugerencia Tab:
        motor.procesar_espacio("muchas").expect("muchas");
        let sugerencia = motor
            .sugerir_tab("")
            .expect("consultar bigrama")
            .expect("debe existir predicción Tab");

        assert_eq!(sugerencia.texto, "gracias");
        assert_eq!(sugerencia.modo, ModoSugerenciaTab::PrediccionSiguientePalabra);
    }

    #[test]
    fn importa_semilla_json_y_exporta_importa_archivos_sqlite_portatiles() {
        let mut motor_origen = crear_motor_prueba();

        // Carga de semilla JSON minimalista (sin campos opcionales redundantes)
        let semilla_json = r#"{
            "diccionario_personal": [
                { "palabra": "tauri", "frecuencia": 25 }
            ],
            "reemplazos_aprendidos": [
                { "palabra_escrita": "qeu", "palabra_preferida": "que", "frecuencia": 12 },
                { "palabra_escrita": "tmb", "palabra_preferida": "también" }
            ],
            "bigramas": [
                { "palabra_anterior": "buenos", "palabra_actual": "días", "frecuencia": 18 }
            ]
        }"#;

        let resumen = motor_origen
            .importar_json(semilla_json, ModoImportacion::Fusionar)
            .expect("importar semilla JSON");
        assert_eq!(resumen.palabras_procesadas, 1);
        assert_eq!(resumen.reemplazos_procesados, 2);
        assert_eq!(resumen.bigramas_procesados, 1);

        // Exportar e importar archivo .sqlite real en carpeta temporal del sistema
        let marca_tiempo = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("reloj válido")
            .as_nanos();
        let ruta_sqlite = std::env::temp_dir().join(format!("glyph_test_{marca_tiempo}.sqlite"));

        motor_origen
            .exportar_archivo_sqlite(&ruta_sqlite)
            .expect("exportar archivo .sqlite");

        let mut motor_destino = crear_motor_prueba();
        motor_destino
            .importar_archivo_sqlite(&ruta_sqlite, ModoImportacion::ReemplazarTodo)
            .expect("importar archivo .sqlite en otra instancia");

        let _ = std::fs::remove_file(&ruta_sqlite);

        // Verificar que la instancia destino aplica inmediatamente los reemplazos y diccionario importados
        match motor_destino.procesar_espacio("Tmb").expect("evaluar Tmb").decision {
            DecisionEspacio::Reemplazar { correccion, .. } => assert_eq!(correccion, "También"),
            otra => panic!("se esperaba 'También' tras importar .sqlite, se obtuvo: {otra:?}"),
        }

        assert_eq!(
            motor_destino
                .procesar_espacio("tauri")
                .expect("evaluar tauri")
                .decision,
            DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::PalabraYaValida
            }
        );
    }
}
