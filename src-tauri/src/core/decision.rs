//! Motor de decisión lingüística para `Espacio` (autocorrección directa) y
//! `Tab` (sugerencia única no invasiva).
//!
//! Garantiza las dos reglas centrales de experiencia de usuario de Glyph:
//! 1. Al presionar `Espacio`, solo corrige cuando existe una única candidata clara
//!    y de alta confianza; ante ambigüedad o código técnico, no altera el texto.
//! 2. Para el mini-popup de `Tab`, selecciona como máximo una única sugerencia (la
//!    de mayor probabilidad); si ninguna es confiable, devuelve `None` para que la
//!    tecla `Tab` conserve su comportamiento normal.

use serde::{Deserialize, Serialize};

use super::error::ErrorNucleo;
use super::qwerty::{distancia_edicion_qwerty, normalizar_para_prefijo};

/// Candidata léxica proveniente del índice SymSpell, bigramas o memoria SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidataLexica {
    pub palabra: String,
    pub frecuencia: u64,
    /// `true` cuando proviene de un par `(palabra_escrita -> palabra_elegida_final)`
    /// aprendido explícitamente tras una corrección revertida por el usuario.
    pub es_reemplazo_aprendido: bool,
}

impl CandidataLexica {
    #[must_use]
    pub fn nueva(palabra: impl Into<String>, frecuencia: u64) -> Self {
        Self {
            palabra: palabra.into(),
            frecuencia,
            es_reemplazo_aprendido: false,
        }
    }

    #[must_use]
    pub fn aprendida(palabra: impl Into<String>, frecuencia: u64) -> Self {
        Self {
            palabra: palabra.into(),
            frecuencia,
            es_reemplazo_aprendido: true,
        }
    }
}

/// Razón explícita por la cual `Espacio` decidió respetar intacto lo escrito.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotivoNoModificar {
    PalabraYaValida,
    TokenExcluido,
    SinCandidatasConfiables,
    AmbiguedadDetectada,
}

/// Resultado determinista al presionar la tecla `Espacio`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DecisionEspacio {
    NoModificar {
        motivo: MotivoNoModificar,
    },
    Reemplazar {
        original: String,
        correccion: String,
        costo_edicion: f64,
        confianza: f64,
    },
}

/// Origen funcional de la sugerencia mostrada en el mini-popup sin foco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModoSugerenciaTab {
    CompletadoPalabraActual,
    PrediccionSiguientePalabra,
}

/// Sugerencia única lista para presentarse en el mini-popup aceptable con `Tab`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SugerenciaTab {
    pub texto: String,
    pub modo: ModoSugerenciaTab,
    pub confianza: f64,
}

/// Parámetros de sensibilidad y anti-ambigüedad del motor de decisión.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ConfiguracionDecision {
    pub longitud_minima_palabra: usize,
    pub longitud_minima_prefijo_tab: usize,
    pub costo_maximo_espacio: f64,
    pub confianza_minima_espacio: f64,
    pub margen_minimo_sin_ambiguedad: f64,
    pub confianza_minima_tab: f64,
}

impl Default for ConfiguracionDecision {
    fn default() -> Self {
        Self {
            longitud_minima_palabra: 2,
            longitud_minima_prefijo_tab: 2,
            costo_maximo_espacio: 1.15,
            confianza_minima_espacio: 0.56,
            margen_minimo_sin_ambiguedad: 0.06,
            confianza_minima_tab: 0.32,
        }
    }
}

impl ConfiguracionDecision {
    pub fn validar(&self) -> Result<(), ErrorNucleo> {
        if self.longitud_minima_palabra == 0 || self.longitud_minima_prefijo_tab == 0 {
            return Err(ErrorNucleo::ConfiguracionInvalida(
                "las longitudes mínimas deben ser mayores que cero",
            ));
        }
        if self.costo_maximo_espacio <= 0.0 {
            return Err(ErrorNucleo::ConfiguracionInvalida(
                "el costo máximo para Espacio debe ser positivo",
            ));
        }
        if !(0.0..=1.0).contains(&self.confianza_minima_espacio)
            || !(0.0..=1.0).contains(&self.confianza_minima_tab)
        {
            return Err(ErrorNucleo::ConfiguracionInvalida(
                "los umbrales de confianza deben estar en el rango [0.0, 1.0]",
            ));
        }
        if self.margen_minimo_sin_ambiguedad < 0.0 {
            return Err(ErrorNucleo::ConfiguracionInvalida(
                "el margen anti-ambigüedad no puede ser negativo",
            ));
        }
        Ok(())
    }
}

/// Motor puro de decisión que evalúa pulsaciones de `Espacio` y sugerencias de `Tab`.
#[derive(Debug, Clone, Default)]
pub struct MotorDecision {
    configuracion: ConfiguracionDecision,
}

impl MotorDecision {
    pub fn nuevo(configuracion: ConfiguracionDecision) -> Result<Self, ErrorNucleo> {
        configuracion.validar()?;
        Ok(Self { configuracion })
    }

    #[must_use]
    pub const fn configuracion(&self) -> &ConfiguracionDecision {
        &self.configuracion
    }

    /// Evalúa si al presionar `Espacio` debe autocorregirse `palabra_escrita` o dejarse intacta.
    #[must_use]
    pub fn evaluar_espacio(
        &self,
        palabra_escrita: &str,
        palabra_es_valida_en_diccionario: bool,
        candidatas: &[CandidataLexica],
    ) -> DecisionEspacio {
        self.evaluar_espacio_contextual(
            palabra_escrita,
            palabra_es_valida_en_diccionario,
            candidatas,
            &[],
        )
    }

    /// Evalúa `Espacio` integrando además el contexto de bigramas de la palabra previa
    /// y corrigiendo dobles mayúsculas accidentales (`HOla` -> `Hola`).
    #[must_use]
    pub fn evaluar_espacio_contextual(
        &self,
        palabra_escrita: &str,
        palabra_es_valida_en_diccionario: bool,
        candidatas: &[CandidataLexica],
        candidatas_bigrama: &[CandidataLexica],
    ) -> DecisionEspacio {
        if debe_excluir_token(palabra_escrita, self.configuracion.longitud_minima_palabra) {
            return DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::TokenExcluido,
            };
        }

        // Prioridad máxima: par explícito aprendido cuando el usuario corrigió a Glyph antes.
        if let Some(aprendida) = candidatas
            .iter()
            .filter(|c| c.es_reemplazo_aprendido)
            .max_by_key(|c| c.frecuencia)
        {
            let correccion = aplicar_patron_mayusculas(palabra_escrita, &aprendida.palabra);
            if correccion == palabra_escrita {
                return DecisionEspacio::NoModificar {
                    motivo: MotivoNoModificar::PalabraYaValida,
                };
            }
            let costo = distancia_edicion_qwerty(palabra_escrita, &aprendida.palabra);
            return DecisionEspacio::Reemplazar {
                original: palabra_escrita.to_string(),
                correccion,
                costo_edicion: costo,
                confianza: 1.0,
            };
        }

        if palabra_es_valida_en_diccionario {
            if es_doble_mayuscula_accidental(palabra_escrita) {
                let normalizada = aplicar_patron_mayusculas(palabra_escrita, palabra_escrita);
                if normalizada != palabra_escrita {
                    return DecisionEspacio::Reemplazar {
                        original: palabra_escrita.to_string(),
                        correccion: normalizada,
                        costo_edicion: 0.10,
                        confianza: 0.98,
                    };
                }
            }
            return DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::PalabraYaValida,
            };
        }

        let longitud_escrita = palabra_escrita.chars().count();
        let costo_tope = costo_maximo_segun_longitud(
            self.configuracion.costo_maximo_espacio,
            longitud_escrita,
        );
        let proteger_inicial_propia = es_titulo_corto_vulnerable(palabra_escrita, longitud_escrita);
        let inicial_escrita_norm = normalizar_para_prefijo(palabra_escrita).chars().next();
        let total_bigrama: u64 = candidatas_bigrama.iter().map(|b| b.frecuencia).sum();

        let mut evaluadas: Vec<(&CandidataLexica, f64, f64)> = candidatas
            .iter()
            .filter_map(|candidata| {
                if proteger_inicial_propia
                    && normalizar_para_prefijo(&candidata.palabra).chars().next()
                        != inicial_escrita_norm
                {
                    return None;
                }
                let costo = distancia_edicion_qwerty(palabra_escrita, &candidata.palabra);
                if costo <= 0.0 || costo > costo_tope {
                    return None;
                }
                let bono_ctx = if total_bigrama > 0 {
                    candidatas_bigrama
                        .iter()
                        .find(|b| misma_palabra_sin_mayusculas(&b.palabra, &candidata.palabra))
                        .map_or(0.0, |b| {
                            ((b.frecuencia as f64) / (total_bigrama as f64) * 0.08).clamp(0.0, 0.08)
                        })
                } else {
                    0.0
                };
                let confianza = (calcular_confianza_espacio(
                    costo,
                    costo_tope,
                    candidata.frecuencia,
                ) + bono_ctx)
                    .clamp(0.0, 1.0);
                Some((candidata, costo, confianza))
            })
            .collect();

        evaluadas.sort_by(|a, b| b.2.total_cmp(&a.2));

        let Some((mejor, mejor_costo, mejor_confianza)) = evaluadas.first().copied() else {
            return DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::SinCandidatasConfiables,
            };
        };

        if mejor_confianza < self.configuracion.confianza_minima_espacio {
            return DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::SinCandidatasConfiables,
            };
        }

        let mejor_base_norm = normalizar_para_prefijo(&mejor.palabra);

        // Verificación estricta de ambigüedad frente a una segunda palabra distinta válida,
        // sin dejar que una variante más costosa de la misma base diacrítica (ej. `necesitó` frente a `necesito` para `neceisto`) bloquee la corrección.
        if let Some((segunda, _, segunda_confianza)) = evaluadas
            .iter()
            .skip(1)
            .find(|(cand, cand_costo, _)| {
                if misma_palabra_sin_mayusculas(&cand.palabra, &mejor.palabra) {
                    return false;
                }
                if normalizar_para_prefijo(&cand.palabra) == mejor_base_norm
                    && (*cand_costo - mejor_costo) >= 0.15
                {
                    return false;
                }
                true
            })
            .copied()
        {
            let margen = mejor_confianza - segunda_confianza;
            if margen < self.configuracion.margen_minimo_sin_ambiguedad {
                let _ = segunda;
                return DecisionEspacio::NoModificar {
                    motivo: MotivoNoModificar::AmbiguedadDetectada,
                };
            }
        }

        let correccion = aplicar_patron_mayusculas(palabra_escrita, &mejor.palabra);
        if correccion == palabra_escrita {
            return DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::PalabraYaValida,
            };
        }

        DecisionEspacio::Reemplazar {
            original: palabra_escrita.to_string(),
            correccion,
            costo_edicion: mejor_costo,
            confianza: mejor_confianza,
        }
    }

    /// Selecciona como máximo UNA sugerencia para mostrar en el mini-popup aceptable con `Tab`
    /// mientras el usuario escribe una palabra parcial.
    #[must_use]
    pub fn evaluar_completado_tab(
        &self,
        prefijo_actual: &str,
        candidatas: &[CandidataLexica],
    ) -> Option<SugerenciaTab> {
        self.evaluar_completado_tab_contextual(prefijo_actual, candidatas, &[])
    }

    /// Evalúa el completado con `Tab` integrando cobertura del tramo final y contexto de bigramas,
    /// devolviendo siempre como máximo UNA única sugerencia.
    #[must_use]
    pub fn evaluar_completado_tab_contextual(
        &self,
        prefijo_actual: &str,
        candidatas: &[CandidataLexica],
        candidatas_bigrama: &[CandidataLexica],
    ) -> Option<SugerenciaTab> {
        let longitud_caracteres = prefijo_actual.chars().count();
        if longitud_caracteres < self.configuracion.longitud_minima_prefijo_tab
            || debe_excluir_token(prefijo_actual, self.configuracion.longitud_minima_prefijo_tab)
        {
            return None;
        }

        let prefijo_norm = normalizar_para_prefijo(prefijo_actual);
        let total_bigrama: u64 = candidatas_bigrama.iter().map(|b| b.frecuencia).sum();

        let mejor = candidatas
            .iter()
            .filter_map(|candidata| {
                let cand_norm = normalizar_para_prefijo(&candidata.palabra);
                let cand_len = candidata.palabra.chars().count();
                let misma_forma = misma_palabra_sin_mayusculas(&candidata.palabra, prefijo_actual);
                if cand_len < longitud_caracteres
                    || (cand_len == longitud_caracteres && misma_forma)
                    || !cand_norm.starts_with(&prefijo_norm)
                {
                    return None;
                }

                let ahorro = cand_len.saturating_sub(longitud_caracteres);
                if longitud_caracteres <= 3 && !candidata.es_reemplazo_aprendido && ahorro < 2 {
                    return None;
                }

                let cobertura = (longitud_caracteres as f64) / (cand_len as f64);
                let bono_ahorro = if ahorro == 0 {
                    0.08
                } else if ahorro == 1 && longitud_caracteres >= 5 {
                    0.06
                } else {
                    ((ahorro.min(6) as f64) / 6.0) * 0.12
                };
                let bono_aprendido = if candidata.es_reemplazo_aprendido {
                    0.20
                } else {
                    0.0
                };
                let bono_contexto = if total_bigrama > 0 {
                    candidatas_bigrama
                        .iter()
                        .find(|b| misma_palabra_sin_mayusculas(&b.palabra, &candidata.palabra))
                        .map_or(0.0, |b| {
                            ((b.frecuencia as f64) / (total_bigrama as f64) * 0.18).clamp(0.0, 0.18)
                        })
                } else {
                    0.0
                };

                let confianza = (cobertura * 0.20
                    + bono_ahorro
                    + bono_frecuencia(candidata.frecuencia, 0.62)
                    + bono_aprendido
                    + bono_contexto)
                    .clamp(0.0, 1.0);

                if confianza < self.configuracion.confianza_minima_tab {
                    return None;
                }

                Some((candidata, confianza))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))?;

        Some(SugerenciaTab {
            texto: aplicar_patron_mayusculas(prefijo_actual, &mejor.0.palabra),
            modo: ModoSugerenciaTab::CompletadoPalabraActual,
            confianza: mejor.1,
        })
    }

    /// Selecciona como máximo UNA predicción de siguiente palabra (bigrama) tras un `Espacio`.
    #[must_use]
    pub fn evaluar_prediccion_tab(&self, candidatas_bigrama: &[CandidataLexica]) -> Option<SugerenciaTab> {
        let total_frecuencia: u64 = candidatas_bigrama.iter().map(|c| c.frecuencia).sum();
        if total_frecuencia == 0 {
            return None;
        }

        let mejor = candidatas_bigrama
            .iter()
            .filter(|c| !c.palabra.trim().is_empty())
            .max_by_key(|c| c.frecuencia)?;

        let proporcion = (mejor.frecuencia as f64) / (total_frecuencia as f64);
        let confianza = (proporcion * 0.75 + bono_frecuencia(mejor.frecuencia, 0.25)).clamp(0.0, 1.0);

        if confianza < self.configuracion.confianza_minima_tab {
            return None;
        }

        Some(SugerenciaTab {
            texto: mejor.palabra.clone(),
            modo: ModoSugerenciaTab::PrediccionSiguientePalabra,
            confianza,
        })
    }
}

/// Descarta tokens técnicos, numéricos, URLs, correos, siglas pluralizadas (`IDs`, `URLs`)
/// o identificadores `camelCase` / `snake_case`.
#[must_use]
pub fn debe_excluir_token(token: &str, longitud_minima: usize) -> bool {
    let caracteres: Vec<char> = token.chars().collect();
    if caracteres.len() < longitud_minima {
        return true;
    }

    if token.contains("://") || token.starts_with("www.") || token.contains('@') {
        return true;
    }

    let mut tiene_minuscula = false;
    let mut cantidad_minusculas = 0_usize;
    let mut mayusculas_iniciales = 0_usize;
    let mut mayuscula_despues_de_minuscula = false;

    for (indice, &c) in caracteres.iter().enumerate() {
        if c.is_ascii_digit() || matches!(c, '_' | '/' | '\\' | '#' | '$') {
            return true;
        }
        if !c.is_alphabetic() && c != '-' {
            return true;
        }
        if c.is_lowercase() {
            tiene_minuscula = true;
            cantidad_minusculas += 1;
        } else if c.is_uppercase() {
            if !tiene_minuscula {
                mayusculas_iniciales += 1;
            } else if indice > 0 {
                mayuscula_despues_de_minuscula = true;
            }
        }
    }

    if mayuscula_despues_de_minuscula {
        return true;
    }

    // Protege siglas pluralizadas ("IDs", "IPs", "URLs", "PDFs", "APIs") permitiendo
    // corregir el desliz de Shift sostenido en palabras reales ("HOla", "CAncion", "TRabajo").
    if tiene_minuscula && (mayusculas_iniciales >= 3 || (mayusculas_iniciales == 2 && cantidad_minusculas < 2)) {
        return true;
    }

    false
}

/// Transfiere el estilo de capitalización del usuario (`todo minúsculas`, `Inicial` o `TODO MAYÚSCULAS`)
/// hacia la palabra corregida o sugerida.
#[must_use]
pub fn aplicar_patron_mayusculas(referencia_usuario: &str, destino: &str) -> String {
    let letras_ref: Vec<char> = referencia_usuario
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect();

    if letras_ref.is_empty() {
        return destino.to_string();
    }

    let todo_mayusculas =
        letras_ref.len() > 1 && letras_ref.iter().all(|c| c.is_uppercase());
    if todo_mayusculas {
        return destino.chars().flat_map(char::to_uppercase).collect();
    }

    let inicial_mayuscula = referencia_usuario
        .chars()
        .next()
        .is_some_and(char::is_uppercase);

    if inicial_mayuscula {
        let mut iter = destino.chars();
        let Some(primera) = iter.next() else {
            return String::new();
        };
        let mut resultado: String = primera.to_uppercase().collect();
        resultado.extend(iter.flat_map(char::to_lowercase));
        return resultado;
    }

    destino.chars().flat_map(char::to_lowercase).collect()
}

fn costo_maximo_segun_longitud(costo_base: f64, longitud_caracteres: usize) -> f64 {
    match longitud_caracteres {
        0..=3 => (costo_base * 0.65).max(0.70),
        4 => costo_base,
        5..=6 => costo_base * 1.18,
        _ => costo_base * 1.42,
    }
}

fn calcular_confianza_espacio(costo: f64, costo_maximo: f64, frecuencia: u64) -> f64 {
    let componente_geometrica = (1.0 - (costo / costo_maximo) * 0.60).clamp(0.0, 1.0);
    let componente_frecuencia = bono_frecuencia(frecuencia, 0.24);
    (componente_geometrica * 0.80 + componente_frecuencia).clamp(0.0, 1.0)
}

fn bono_frecuencia(frecuencia: u64, tope: f64) -> f64 {
    if frecuencia == 0 {
        return 0.0;
    }
    (((frecuencia as f64) + 1.0).ln() / 11.6 * tope).clamp(0.0, tope)
}

fn misma_palabra_sin_mayusculas(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// Detecta palabras cortas (`<= 5` letras) escritas con mayúscula inicial y resto en minúsculas
/// (ej. nombres propios cortos como `"Sara"`, `"Juan"`, `"Mateo"` o inicios de frase cortos)
/// para evitar sustituir su letra inicial por otra consonante distinta.
fn es_titulo_corto_vulnerable(palabra: &str, longitud_caracteres: usize) -> bool {
    if !(2..=5).contains(&longitud_caracteres) {
        return false;
    }
    let mut iter = palabra.chars();
    let Some(primera) = iter.next() else {
        return false;
    };
    primera.is_uppercase() && iter.all(|c| !c.is_uppercase())
}

/// Detecta el desliz mecánico de mantener presionado `Shift` durante las dos primeras letras
/// de una palabra de 4+ letras seguida únicamente de minúsculas (ej. `"HOla"`, `"ESpañol"`, `"TRabajo"`),
/// sin tocar siglas pluralizadas como `"IDs"` o `"APIs"`.
fn es_doble_mayuscula_accidental(palabra: &str) -> bool {
    let caracteres: Vec<char> = palabra.chars().collect();
    if caracteres.len() < 4 || caracteres.iter().any(|c| !c.is_alphabetic()) {
        return false;
    }
    caracteres[0].is_uppercase()
        && caracteres[1].is_uppercase()
        && caracteres[2..].len() >= 2
        && caracteres[2..].iter().all(|c| c.is_lowercase())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn espacio_corrige_candidata_unica_clara_por_tilde_o_tecla_vecina() {
        let motor = MotorDecision::default();

        // Caso 1: falta de tilde en español + preservación de mayúscula inicial
        let decision_tilde = motor.evaluar_espacio(
            "Cancion",
            false,
            &[CandidataLexica::nueva("canción", 12_000)],
        );
        assert_eq!(
            decision_tilde,
            DecisionEspacio::Reemplazar {
                original: "Cancion".to_string(),
                correccion: "Canción".to_string(),
                costo_edicion: super::super::qwerty::COSTO_CAMBIO_TILDE,
                confianza: match decision_tilde {
                    DecisionEspacio::Reemplazar { confianza, .. } => confianza,
                    _ => 0.0,
                },
            }
        );

        // Caso 2: tecla vecina directa ('p' junto a 'o') en mayúsculas sostenidas
        let decision_vecina = motor.evaluar_espacio(
            "HPLA",
            false,
            &[
                CandidataLexica::nueva("hola", 50_000),
                CandidataLexica::nueva("hilo", 2_000),
            ],
        );
        match decision_vecina {
            DecisionEspacio::Reemplazar { correccion, .. } => assert_eq!(correccion, "HOLA"),
            otra => panic!("se esperaba reemplazo claro, se obtuvo: {otra:?}"),
        }
    }

    #[test]
    fn espacio_no_modifica_ante_ambiguedad_entre_dos_palabras_validas() {
        let motor = MotorDecision::default();

        // 'x' es físicamente vecina simétrica tanto de 'z' como de 's' en la fila inferior:
        // "caxa" está a idéntica distancia QWERTY de "caza" y "casa" con frecuencias cercanas.
        let decision = motor.evaluar_espacio(
            "caxa",
            false,
            &[
                CandidataLexica::nueva("casa", 8_000),
                CandidataLexica::nueva("caza", 6_500),
            ],
        );

        assert_eq!(
            decision,
            DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::AmbiguedadDetectada
            }
        );
    }

    #[test]
    fn espacio_respeta_palabras_validas_y_codigo_fuente() {
        let motor = MotorDecision::default();

        // Palabra ya válida en diccionario
        let valida = motor.evaluar_espacio("hola", true, &[CandidataLexica::nueva("hala", 500)]);
        assert_eq!(
            valida,
            DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::PalabraYaValida
            }
        );

        // Identificadores técnicos camelCase, snake_case y URLs nunca se tocan
        for token_tecnico in ["useEffect", "mi_variable", "https://elytras.dev", "v2", "a"] {
            let resultado = motor.evaluar_espacio(
                token_tecnico,
                false,
                &[CandidataLexica::nueva("efecto", 10_000)],
            );
            assert_eq!(
                resultado,
                DecisionEspacio::NoModificar {
                    motivo: MotivoNoModificar::TokenExcluido
                },
                "falló exclusión para {token_tecnico}"
            );
        }
    }

    #[test]
    fn espacio_aplica_reemplazo_aprendido_del_usuario_con_maxima_prioridad() {
        let motor = MotorDecision::default();

        let decision = motor.evaluar_espacio(
            "tmb",
            false,
            &[
                CandidataLexica::aprendida("también", 15),
                CandidataLexica::nueva("tumba", 4_000),
            ],
        );

        assert_eq!(
            decision,
            DecisionEspacio::Reemplazar {
                original: "tmb".to_string(),
                correccion: "también".to_string(),
                costo_edicion: distancia_edicion_qwerty("tmb", "también"),
                confianza: 1.0,
            }
        );
    }

    #[test]
    fn tab_devuelve_una_unica_sugerencia_o_none_sin_estorbar() {
        let motor = MotorDecision::default();

        // Completado de palabra reconociendo tildes futuras ("murcie" -> "murciélago")
        let sugerencia = motor
            .evaluar_completado_tab(
                "Murcie",
                &[
                    CandidataLexica::nueva("murciélago", 3_500),
                    CandidataLexica::nueva("murciano", 400),
                ],
            )
            .expect("debe elegir la mejor sugerencia única");

        assert_eq!(sugerencia.texto, "Murciélago");
        assert_eq!(sugerencia.modo, ModoSugerenciaTab::CompletadoPalabraActual);

        // Si no hay coincidencias confiables, retorna None para no interceptar Tab
        assert!(motor
            .evaluar_completado_tab("xyz", &[CandidataLexica::nueva("casa", 10_000)])
            .is_none());

        // Predicción de siguiente palabra por bigrama
        let siguiente = motor
            .evaluar_prediccion_tab(&[
                CandidataLexica::nueva("gracias", 45),
                CandidataLexica::nueva("veces", 12),
            ])
            .expect("debe sugerir el bigrama dominante");

        assert_eq!(siguiente.texto, "gracias");
        assert_eq!(siguiente.modo, ModoSugerenciaTab::PrediccionSiguientePalabra);
    }

    #[test]
    fn espacio_protege_inicial_mayuscula_corta_de_falsos_positivos() {
        let motor = MotorDecision::default();

        // Nombres propios o inicios cortos ("Sara", "Dame" si no estuviera) nunca cambian su consonante inicial
        let decision_nombre = motor.evaluar_espacio(
            "Sara",
            false,
            &[CandidataLexica::nueva("para", 65_000)],
        );
        assert_eq!(
            decision_nombre,
            DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::SinCandidatasConfiables
            }
        );

        // Pero cuando la inicial coincide ("Aroz" -> "Arroz"), sí corrige respetando la mayúscula
        let decision_misma_inicial = motor.evaluar_espacio(
            "Aroz",
            false,
            &[CandidataLexica::nueva("arroz", 22_000)],
        );
        match decision_misma_inicial {
            DecisionEspacio::Reemplazar { correccion, .. } => assert_eq!(correccion, "Arroz"),
            otra => panic!("se esperaba 'Arroz', se obtuvo: {otra:?}"),
        }
    }
}
