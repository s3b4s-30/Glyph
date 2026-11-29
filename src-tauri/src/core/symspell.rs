//! Índice léxico en memoria basado en borrados simétricos (*SymSpell*) con
//! indexación por prefijo compacto y soporte nativo para español.
//!
//! Diseñado para cumplir simultáneamente dos metas de Glyph:
//! - **Latencia de microsegundos:** recupera candidatas ortográficas sin recorrer
//!   el diccionario completo mediante claves precalculadas de borrado simétrico.
//! - **Huella mínima de RAM:** almacena cada palabra una sola vez en un vector
//!   contiguo y referencia sus entradas con identificadores `u32` de 4 bytes,
//!   restringiendo las combinaciones de borrado a un prefijo acotado.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::decision::{
    aplicar_patron_mayusculas, CandidataLexica, DecisionEspacio, ModoSugerenciaTab, MotorDecision,
    SugerenciaTab,
};
use super::error::ErrorNucleo;
use super::qwerty::{distancia_edicion_qwerty, normalizar_para_prefijo};

type IdTermino = u32;

#[derive(Debug, Clone)]
struct EntradaDiccionario {
    palabra: String,
    palabra_minusculas: String,
    longitud_caracteres: usize,
    frecuencia: u64,
}

#[derive(Debug, Clone)]
struct ReemplazoPersonal {
    palabra_preferida: String,
    frecuencia: u64,
}

/// Parámetros de construcción y consulta del índice SymSpell en memoria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfiguracionSymSpell {
    /// Número máximo de caracteres borrados al indexar y consultar (recomendado: `2`).
    pub distancia_maxima_edicion: usize,
    /// Longitud del prefijo sobre el que se generan borrados (recomendado: `8`).
    pub longitud_prefijo_indice: usize,
    /// Límite superior de candidatas devueltas al motor de decisión para `Espacio`.
    pub maximo_candidatas_espacio: usize,
    /// Límite superior de candidatas por prefijo devueltas para `Tab`.
    pub maximo_candidatas_prefijo: usize,
}

impl Default for ConfiguracionSymSpell {
    fn default() -> Self {
        Self {
            distancia_maxima_edicion: 2,
            longitud_prefijo_indice: 8,
            maximo_candidatas_espacio: 20,
            maximo_candidatas_prefijo: 48,
        }
    }
}

impl ConfiguracionSymSpell {
    pub fn validar(&self) -> Result<(), ErrorNucleo> {
        if self.distancia_maxima_edicion == 0 || self.distancia_maxima_edicion > 3 {
            return Err(ErrorNucleo::ConfiguracionInvalida(
                "la distancia máxima de SymSpell debe estar entre 1 y 3",
            ));
        }
        if self.longitud_prefijo_indice <= self.distancia_maxima_edicion {
            return Err(ErrorNucleo::ConfiguracionInvalida(
                "la longitud de prefijo de SymSpell debe superar la distancia máxima",
            ));
        }
        if self.maximo_candidatas_espacio == 0 || self.maximo_candidatas_prefijo == 0 {
            return Err(ErrorNucleo::ConfiguracionInvalida(
                "los límites de candidatas deben ser mayores que cero",
            ));
        }
        Ok(())
    }
}

/// Índice en memoria para búsqueda aproximada (SymSpell) y completado de prefijos.
#[derive(Debug, Clone, Default)]
pub struct IndiceSymSpell {
    configuracion: ConfiguracionSymSpell,
    entradas: Vec<EntradaDiccionario>,
    /// Mapa exacto en minúsculas (conservando tildes y `ñ`) -> índice `u32`.
    indice_exacto_minusculas: HashMap<String, IdTermino>,
    /// Árbol ordenado por clave sin diacríticos para completado de prefijos en `O(log N + K)`.
    terminos_por_clave_normalizada: BTreeMap<String, Vec<IdTermino>>,
    /// Tabla hash de variantes con `0..=d` borrados sobre el prefijo normalizado.
    indice_borrados: HashMap<String, Vec<IdTermino>>,
    /// Pares `(palabra_escrita_minusculas -> reemplazo_preferido)` aprendidos del usuario.
    reemplazos_aprendidos: HashMap<String, ReemplazoPersonal>,
    /// Pares `(palabra_escrita_minusculas, correccion_rechazada_minusculas)` inhibidos.
    rechazos_aprendidos: HashSet<(String, String)>,
}

impl IndiceSymSpell {
    pub fn nuevo(configuracion: ConfiguracionSymSpell) -> Result<Self, ErrorNucleo> {
        configuracion.validar()?;
        Ok(Self {
            configuracion,
            ..Self::default()
        })
    }

    #[must_use]
    pub const fn configuracion(&self) -> &ConfiguracionSymSpell {
        &self.configuracion
    }

    /// Cantidad total de palabras únicas almacenadas actualmente en el diccionario.
    #[must_use]
    pub fn total_palabras(&self) -> usize {
        self.entradas.len()
    }

    /// Inserta una palabra o acumula su frecuencia si ya existía con la misma ortografía.
    ///
    /// Devuelve `true` si se creó una nueva entrada, o `false` si se actualizó una existente
    /// o la entrada estaba vacía.
    pub fn insertar_palabra(&mut self, palabra: &str, frecuencia: u64) -> bool {
        let limpia = palabra.trim();
        if limpia.is_empty() {
            return false;
        }

        let palabra_minusculas: String = limpia.chars().flat_map(char::to_lowercase).collect();
        let frecuencia_efectiva = frecuencia.max(1);

        if let Some(&id_existente) = self.indice_exacto_minusculas.get(&palabra_minusculas) {
            if let Some(entrada) = self.entradas.get_mut(id_existente as usize) {
                entrada.frecuencia = entrada.frecuencia.saturating_add(frecuencia_efectiva);
            }
            return false;
        }

        let Ok(id_nuevo) = IdTermino::try_from(self.entradas.len()) else {
            return false;
        };

        let clave_normalizada = normalizar_para_prefijo(limpia);
        let longitud_caracteres = palabra_minusculas.chars().count();

        self.entradas.push(EntradaDiccionario {
            palabra: palabra_minusculas.clone(),
            palabra_minusculas: palabra_minusculas.clone(),
            longitud_caracteres,
            frecuencia: frecuencia_efectiva,
        });

        self.indice_exacto_minusculas
            .insert(palabra_minusculas, id_nuevo);

        self.terminos_por_clave_normalizada
            .entry(clave_normalizada.clone())
            .or_default()
            .push(id_nuevo);

        let prefijo_clave = recortar_prefijo_caracteres(
            &clave_normalizada,
            self.configuracion.longitud_prefijo_indice,
        );
        let variantes = generar_variantes_borrado(
            &prefijo_clave,
            self.configuracion.distancia_maxima_edicion,
        );

        for variante in variantes {
            let lista = self.indice_borrados.entry(variante).or_default();
            if lista.last().copied() != Some(id_nuevo) {
                lista.push(id_nuevo);
            }
        }

        true
    }

    /// Carga un conjunto de pares `(palabra, frecuencia)` en una sola pasada.
    pub fn insertar_lote<'a, I>(&mut self, entradas: I)
    where
        I: IntoIterator<Item = (&'a str, u64)>,
    {
        for (palabra, frecuencia) in entradas {
            self.insertar_palabra(palabra, frecuencia);
        }
    }

    /// Registra en memoria un reemplazo personal aprendido del usuario
    /// `(palabra_escrita -> palabra_elegida_final)` e indexa también la palabra destino.
    pub fn registrar_reemplazo_aprendido(
        &mut self,
        palabra_escrita: &str,
        palabra_preferida: &str,
        frecuencia: u64,
    ) {
        let origen_limpio = palabra_escrita.trim();
        let destino_limpio = palabra_preferida.trim();
        if origen_limpio.is_empty() || destino_limpio.is_empty() {
            return;
        }

        let clave_origen: String = origen_limpio.chars().flat_map(char::to_lowercase).collect();
        let destino_minusculas: String = destino_limpio
            .chars()
            .flat_map(char::to_lowercase)
            .collect();

        if clave_origen == destino_minusculas {
            self.insertar_palabra(&destino_minusculas, frecuencia.max(1));
            return;
        }

        let frecuencia_efectiva = frecuencia.max(1);
        self.insertar_palabra(&destino_minusculas, frecuencia_efectiva);
        self.rechazos_aprendidos
            .remove(&(clave_origen.clone(), destino_minusculas.clone()));

        self.reemplazos_aprendidos
            .entry(clave_origen)
            .and_modify(|actual| {
                if actual.palabra_preferida == destino_minusculas {
                    actual.frecuencia = actual.frecuencia.saturating_add(frecuencia_efectiva);
                } else if frecuencia_efectiva >= actual.frecuencia {
                    actual.palabra_preferida.clone_from(&destino_minusculas);
                    actual.frecuencia = frecuencia_efectiva;
                }
            })
            .or_insert(ReemplazoPersonal {
                palabra_preferida: destino_minusculas,
                frecuencia: frecuencia_efectiva,
            });
    }

    /// Inhibe en memoria una corrección rechazada por el usuario para `palabra_escrita`.
    pub fn registrar_rechazo_aprendido(&mut self, palabra_escrita: &str, correccion_rechazada: &str) {
        let origen: String = palabra_escrita
            .trim()
            .chars()
            .flat_map(char::to_lowercase)
            .collect();
        let rechazada: String = correccion_rechazada
            .trim()
            .chars()
            .flat_map(char::to_lowercase)
            .collect();

        if origen.is_empty() || rechazada.is_empty() {
            return;
        }

        if let Some(actual) = self.reemplazos_aprendidos.get(&origen) {
            if actual.palabra_preferida == rechazada {
                self.reemplazos_aprendidos.remove(&origen);
            }
        }

        self.rechazos_aprendidos.insert((origen, rechazada));
    }

    /// Verifica si la palabra existe exactamente en el diccionario (insensible a
    /// mayúsculas, pero respetando tildes y `ñ`).
    #[must_use]
    pub fn contiene_palabra_exacta(&self, palabra: &str) -> bool {
        let minusculas: String = palabra.trim().chars().flat_map(char::to_lowercase).collect();
        self.indice_exacto_minusculas.contains_key(&minusculas)
    }

    /// Devuelve la frecuencia registrada de la forma exacta (o `0` si no existe).
    #[must_use]
    pub fn frecuencia_palabra_exacta(&self, palabra: &str) -> u64 {
        let minusculas: String = palabra.trim().chars().flat_map(char::to_lowercase).collect();
        self.indice_exacto_minusculas
            .get(&minusculas)
            .and_then(|&id| self.entradas.get(id as usize))
            .map_or(0, |e| e.frecuencia)
    }

    /// Recupera las candidatas más cercanas para corrección ortográfica usando
    /// borrados simétricos y prefiltrado geométrico QWERTY.
    #[must_use]
    pub fn buscar_candidatas(&self, palabra_escrita: &str) -> Vec<CandidataLexica> {
        let limpia = palabra_escrita.trim();
        if limpia.is_empty() {
            return Vec::new();
        }

        let escrita_minusculas: String = limpia.chars().flat_map(char::to_lowercase).collect();
        let longitud_escrita = escrita_minusculas.chars().count();
        let clave_norm = normalizar_para_prefijo(limpia);

        let mut resultado: Vec<(CandidataLexica, f64)> = Vec::new();

        if let Some(personal) = self.reemplazos_aprendidos.get(&escrita_minusculas) {
            let dist = distancia_edicion_qwerty(&escrita_minusculas, &personal.palabra_preferida);
            resultado.push((
                CandidataLexica::aprendida(personal.palabra_preferida.clone(), personal.frecuencia),
                dist,
            ));
        }

        let prefijo_consulta =
            recortar_prefijo_caracteres(&clave_norm, self.configuracion.longitud_prefijo_indice);
        let variantes_consulta = generar_variantes_borrado(
            &prefijo_consulta,
            self.configuracion.distancia_maxima_edicion,
        );

        let mut ids_vistos = HashSet::new();
        let tolerancia_longitud = self.configuracion.distancia_maxima_edicion;
        let tope_distancia_candidata = (self.configuracion.distancia_maxima_edicion as f64) + 0.50;

        if let Some(ids_misma_base) = self.terminos_por_clave_normalizada.get(&clave_norm) {
            for &id in ids_misma_base {
                ids_vistos.insert(id);
            }
        }

        for variante in &variantes_consulta {
            if let Some(ids) = self.indice_borrados.get(variante) {
                for &id in ids {
                    ids_vistos.insert(id);
                }
            }
        }

        for id in ids_vistos {
            let Some(entrada) = self.entradas.get(id as usize) else {
                continue;
            };

            if entrada.palabra_minusculas == escrita_minusculas {
                continue;
            }

            if self.rechazos_aprendidos.contains(&(
                escrita_minusculas.clone(),
                entrada.palabra_minusculas.clone(),
            )) {
                continue;
            }

            if entrada.longitud_caracteres.abs_diff(longitud_escrita) > tolerancia_longitud {
                continue;
            }

            let distancia = distancia_edicion_qwerty(&escrita_minusculas, &entrada.palabra);
            if distancia <= tope_distancia_candidata {
                resultado.push((
                    CandidataLexica::nueva(entrada.palabra.clone(), entrada.frecuencia),
                    distancia,
                ));
            }
        }

        resultado.sort_by(|a, b| {
            b.0.es_reemplazo_aprendido
                .cmp(&a.0.es_reemplazo_aprendido)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| b.0.frecuencia.cmp(&a.0.frecuencia))
        });

        resultado
            .into_iter()
            .take(self.configuracion.maximo_candidatas_espacio)
            .map(|(candidata, _)| candidata)
            .collect()
    }

    /// Busca palabras del diccionario que comiencen con `prefijo` (ignorando tildes
    /// pendientes) en tiempo logarítmico `O(log N + K)` para el mini-popup de `Tab`.
    #[must_use]
    pub fn buscar_por_prefijo(&self, prefijo: &str) -> Vec<CandidataLexica> {
        let limpio = prefijo.trim();
        let longitud_prefijo = limpio.chars().count();
        if longitud_prefijo == 0 {
            return Vec::new();
        }

        let prefijo_norm = normalizar_para_prefijo(limpio);
        if prefijo_norm.is_empty() {
            return Vec::new();
        }

        let limpio_minusculas: String = limpio.chars().flat_map(char::to_lowercase).collect();
        let mut referencias: Vec<&EntradaDiccionario> = Vec::new();

        for (clave, ids) in self
            .terminos_por_clave_normalizada
            .range(prefijo_norm.clone()..)
        {
            if !clave.starts_with(&prefijo_norm) {
                break;
            }

            for &id in ids {
                let Some(entrada) = self.entradas.get(id as usize) else {
                    continue;
                };
                if entrada.longitud_caracteres < longitud_prefijo {
                    continue;
                }
                if entrada.longitud_caracteres == longitud_prefijo
                    && entrada.palabra_minusculas == limpio_minusculas
                {
                    continue;
                }
                referencias.push(entrada);
            }
        }

        referencias.sort_by(|a, b| {
            b.frecuencia
                .cmp(&a.frecuencia)
                .then_with(|| a.longitud_caracteres.cmp(&b.longitud_caracteres))
        });

        let mut candidatas: Vec<CandidataLexica> = Vec::with_capacity(
            referencias
                .len()
                .min(self.configuracion.maximo_candidatas_prefijo)
                + 1,
        );

        if let Some(personal) = self.reemplazos_aprendidos.get(&limpio_minusculas) {
            candidatas.push(CandidataLexica::aprendida(
                personal.palabra_preferida.clone(),
                personal.frecuencia,
            ));
        }

        for entrada in referencias
            .into_iter()
            .take(self.configuracion.maximo_candidatas_prefijo)
        {
            candidatas.push(CandidataLexica::nueva(
                entrada.palabra.clone(),
                entrada.frecuencia,
            ));
        }

        candidatas
    }

    /// Punto de integración directa para evaluar una pulsación de `Espacio`
    /// combinando el índice SymSpell con las reglas de `MotorDecision`.
    #[must_use]
    pub fn evaluar_palabra_espacio(
        &self,
        motor: &MotorDecision,
        palabra_escrita: &str,
    ) -> DecisionEspacio {
        self.evaluar_palabra_espacio_contextual(motor, palabra_escrita, &[])
    }

    /// Evalúa una pulsación de `Espacio` ponderando también los bigramas previos del usuario.
    #[must_use]
    pub fn evaluar_palabra_espacio_contextual(
        &self,
        motor: &MotorDecision,
        palabra_escrita: &str,
        candidatas_bigrama: &[CandidataLexica],
    ) -> DecisionEspacio {
        let es_valida = self.contiene_palabra_exacta(palabra_escrita);
        let candidatas = self.buscar_candidatas(palabra_escrita);
        motor.evaluar_espacio_contextual(palabra_escrita, es_valida, &candidatas, candidatas_bigrama)
    }

    /// Punto de integración directa para obtener la sugerencia única de completado
    /// en `Tab` mientras el usuario escribe una palabra.
    #[must_use]
    pub fn sugerir_completado_tab(
        &self,
        motor: &MotorDecision,
        prefijo_actual: &str,
    ) -> Option<SugerenciaTab> {
        self.sugerir_completado_tab_contextual(motor, prefijo_actual, &[])
    }

    /// Selecciona como máximo UNA sugerencia `Tab` cubriendo tanto prefijos iniciales como
    /// tramos avanzados/finales de palabra (con o sin tilde/desliz final) y peso de bigramas.
    #[must_use]
    pub fn sugerir_completado_tab_contextual(
        &self,
        motor: &MotorDecision,
        prefijo_actual: &str,
        candidatas_bigrama: &[CandidataLexica],
    ) -> Option<SugerenciaTab> {
        let limpio = prefijo_actual.trim();
        let longitud = limpio.chars().count();
        let limpio_min: String = limpio.chars().flat_map(char::to_lowercase).collect();

        // Evita parpadeo invasivo de Tab en preposiciones/artículos cortos ya completos ("de", "la", "el", "con", "por")
        if longitud <= 3
            && !self.reemplazos_aprendidos.contains_key(&limpio_min)
            && self.frecuencia_palabra_exacta(limpio) >= 8_000
        {
            return None;
        }

        let candidatas = self.buscar_por_prefijo(prefijo_actual);
        if let Some(exacta_prefijo) =
            motor.evaluar_completado_tab_contextual(prefijo_actual, &candidatas, candidatas_bigrama)
        {
            return Some(exacta_prefijo);
        }

        if longitud < 4 || self.contiene_palabra_exacta(limpio) {
            return None;
        }

        if let DecisionEspacio::Reemplazar {
            correccion,
            confianza,
            ..
        } = self.evaluar_palabra_espacio(motor, limpio)
        {
            return Some(SugerenciaTab {
                texto: correccion,
                modo: ModoSugerenciaTab::CompletadoPalabraActual,
                confianza,
            });
        }

        if longitud >= 5 {
            if let Some(por_raiz) =
                self.buscar_cierre_aproximado_por_raiz(limpio, longitud, candidatas_bigrama)
            {
                return Some(por_raiz);
            }
        }

        self.buscar_completado_aproximado_largo(limpio, longitud)
    }

    /// Cuando el usuario ya escribió gran parte de la palabra (≥ 5 letras) y tiene una
    /// variación o desliz en la terminación/cierre (ej. `implementasio` -> `implementación`),
    /// evalúa las palabras que comparten la misma raíz limpia inicial en `O(log N + K)`.
    fn buscar_cierre_aproximado_por_raiz(
        &self,
        escrito: &str,
        longitud_escrita: usize,
        candidatas_bigrama: &[CandidataLexica],
    ) -> Option<SugerenciaTab> {
        let clave_norm = normalizar_para_prefijo(escrito);
        let longitud_raiz = longitud_escrita.saturating_sub(3).clamp(4, 6);
        let raiz = recortar_prefijo_caracteres(&clave_norm, longitud_raiz);
        if raiz.chars().count() < 4 {
            return None;
        }

        let escrito_min: String = escrito.chars().flat_map(char::to_lowercase).collect();
        let total_bigrama: u64 = candidatas_bigrama.iter().map(|b| b.frecuencia).sum();

        let mut mejor: Option<(&EntradaDiccionario, f64)> = None;

        for (clave, ids) in self.terminos_por_clave_normalizada.range(raiz.clone()..) {
            if !clave.starts_with(&raiz) {
                break;
            }

            for &id in ids {
                let Some(entrada) = self.entradas.get(id as usize) else {
                    continue;
                };
                if entrada.longitud_caracteres < longitud_escrita.saturating_sub(1)
                    || entrada.palabra_minusculas == escrito_min
                {
                    continue;
                }
                if self
                    .rechazos_aprendidos
                    .contains(&(escrito_min.clone(), entrada.palabra_minusculas.clone()))
                {
                    continue;
                }

                let dist_tramo = [
                    longitud_escrita.saturating_sub(1),
                    longitud_escrita,
                    longitud_escrita + 1,
                ]
                .into_iter()
                .filter(|&k| k > 0 && k <= entrada.longitud_caracteres)
                .map(|k| {
                    let inicio = recortar_prefijo_caracteres(clave, k);
                    distancia_edicion_qwerty(&clave_norm, &inicio)
                })
                .fold(f64::INFINITY, f64::min);

                let dist_cierre_completo = if entrada.longitud_caracteres <= longitud_escrita + 2 {
                    distancia_edicion_qwerty(escrito, &entrada.palabra)
                } else {
                    f64::INFINITY
                };

                let dist = dist_tramo.min(dist_cierre_completo);
                if dist > 1.15 {
                    continue;
                }

                let bono_bigrama = if total_bigrama > 0 {
                    candidatas_bigrama
                        .iter()
                        .find(|b| b.palabra == entrada.palabra_minusculas)
                        .map_or(0.0, |b| (b.frecuencia as f64) / (total_bigrama as f64) * 0.18)
                } else {
                    0.0
                };

                let cobertura =
                    (longitud_escrita as f64 / entrada.longitud_caracteres as f64).min(1.0);
                let puntaje = (1.0 - dist * 0.45)
                    + cobertura * 0.45
                    + ((entrada.frecuencia as f64 + 1.0).ln() / 32.0)
                    + bono_bigrama;

                if mejor.is_none_or(|(_, actual_max)| puntaje > actual_max) {
                    mejor = Some((entrada, puntaje));
                }
            }
        }

        let (ganadora, puntaje) = mejor?;
        Some(SugerenciaTab {
            texto: aplicar_patron_mayusculas(escrito, &ganadora.palabra),
            modo: ModoSugerenciaTab::CompletadoPalabraActual,
            confianza: puntaje.clamp(0.42, 0.96),
        })
    }

    fn buscar_completado_aproximado_largo(
        &self,
        prefijo_escrito: &str,
        longitud_prefijo: usize,
    ) -> Option<SugerenciaTab> {
        let clave_norm = normalizar_para_prefijo(prefijo_escrito);
        let recorte =
            recortar_prefijo_caracteres(&clave_norm, self.configuracion.longitud_prefijo_indice);
        let variantes = generar_variantes_borrado(&recorte, 1);

        let mut ids_vistos = HashSet::new();
        for var in &variantes {
            if let Some(ids) = self.indice_borrados.get(var) {
                for &id in ids {
                    ids_vistos.insert(id);
                }
            }
        }

        let mejor = ids_vistos
            .into_iter()
            .filter_map(|id| {
                let entrada = self.entradas.get(id as usize)?;
                if entrada.longitud_caracteres <= longitud_prefijo {
                    return None;
                }
                let dist = [
                    longitud_prefijo.saturating_sub(1),
                    longitud_prefijo,
                    longitud_prefijo + 1,
                ]
                .into_iter()
                .filter(|&k| k > 0 && k <= entrada.longitud_caracteres)
                .map(|k| {
                    let inicio_entrada = recortar_prefijo_caracteres(&entrada.palabra, k);
                    distancia_edicion_qwerty(prefijo_escrito, &inicio_entrada)
                })
                .fold(f64::INFINITY, f64::min);

                if dist > 0.90 {
                    return None;
                }
                let puntaje = (1.0 - dist * 0.5) + ((entrada.frecuencia as f64 + 1.0).ln() / 40.0);
                Some((entrada, puntaje))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))?;

        Some(SugerenciaTab {
            texto: aplicar_patron_mayusculas(prefijo_escrito, &mejor.0.palabra),
            modo: ModoSugerenciaTab::CompletadoPalabraActual,
            confianza: mejor.1.clamp(0.40, 0.95),
        })
    }
}

fn recortar_prefijo_caracteres(texto: &str, maximo_caracteres: usize) -> String {
    texto.chars().take(maximo_caracteres).collect()
}

/// Genera el conjunto único de subcadenas resultantes de eliminar entre `0` y
/// `distancia_maxima` caracteres de `clave` (incluyendo la propia `clave`).
fn generar_variantes_borrado(clave: &str, distancia_maxima: usize) -> HashSet<String> {
    let mut resultado = HashSet::new();
    resultado.insert(clave.to_string());

    if distancia_maxima == 0 || clave.chars().count() <= 1 {
        return resultado;
    }

    let mut frontera_actual = vec![clave.to_string()];

    for _nivel in 0..distancia_maxima {
        let mut siguiente_frontera = Vec::new();

        for item in &frontera_actual {
            let caracteres: Vec<char> = item.chars().collect();
            if caracteres.len() <= 1 {
                continue;
            }

            for indice_omitido in 0..caracteres.len() {
                let mut variante = String::with_capacity(item.len());
                for (i, &c) in caracteres.iter().enumerate() {
                    if i != indice_omitido {
                        variante.push(c);
                    }
                }
                if resultado.insert(variante.clone()) {
                    siguiente_frontera.push(variante);
                }
            }
        }

        if siguiente_frontera.is_empty() {
            break;
        }
        frontera_actual = siguiente_frontera;
    }

    resultado
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::core::decision::{ModoSugerenciaTab, MotivoNoModificar};

    fn construir_indice_base() -> IndiceSymSpell {
        let mut indice =
            IndiceSymSpell::nuevo(ConfiguracionSymSpell::default()).expect("configuración válida");
        indice.insertar_lote([
            ("hola", 50_000),
            ("hilo", 4_000),
            ("canción", 18_000),
            ("español", 22_000),
            ("ahora", 35_000),
            ("casa", 28_000),
            ("caza", 24_000),
            ("canto", 9_000),
            ("cantó", 8_500),
            ("arquitectura", 11_000),
            ("murciélago", 3_200),
            ("murciano", 500),
        ]);
        indice
    }

    #[test]
    fn recupera_tildes_enes_vecinas_y_transposiciones_en_palabras_cortas_y_largas() {
        let indice = construir_indice_base();
        let motor = MotorDecision::default();

        // 1. Omisión de tilde y letra 'ñ' con preservación de mayúscula inicial
        assert_eq!(
            indice.evaluar_palabra_espacio(&motor, "Cancion"),
            DecisionEspacio::Reemplazar {
                original: "Cancion".to_string(),
                correccion: "Canción".to_string(),
                costo_edicion: crate::core::qwerty::COSTO_CAMBIO_TILDE,
                confianza: match indice.evaluar_palabra_espacio(&motor, "Cancion") {
                    DecisionEspacio::Reemplazar { confianza, .. } => confianza,
                    _ => 0.0,
                },
            }
        );

        match indice.evaluar_palabra_espacio(&motor, "espanol") {
            DecisionEspacio::Reemplazar { correccion, .. } => assert_eq!(correccion, "español"),
            otra => panic!("se esperaba 'español', se obtuvo: {otra:?}"),
        }

        // 2. Error al inicio y al final en palabras largas que superan longitud_prefijo_indice (8)
        for variante_erronea in ["arqitectura", "arquitetcura"] {
            match indice.evaluar_palabra_espacio(&motor, variante_erronea) {
                DecisionEspacio::Reemplazar { correccion, .. } => {
                    assert_eq!(correccion, "arquitectura", "falló en {variante_erronea}");
                }
                otra => panic!("se esperaba 'arquitectura' para {variante_erronea}: {otra:?}"),
            }
        }
    }

    #[test]
    fn respeta_pares_diacriticos_validos_y_ambiguedad_simetrica() {
        let indice = construir_indice_base();
        let motor = MotorDecision::default();

        // "canto" y "cantó" existen ambos en español: escribir "canto" no debe forzarse a "cantó"
        assert_eq!(
            indice.evaluar_palabra_espacio(&motor, "canto"),
            DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::PalabraYaValida
            }
        );

        // "caxa" encuentra tanto "casa" como "caza" en SymSpell y MotorDecision frena por ambigüedad
        assert_eq!(
            indice.evaluar_palabra_espacio(&motor, "caxa"),
            DecisionEspacio::NoModificar {
                motivo: MotivoNoModificar::AmbiguedadDetectada
            }
        );
    }

    #[test]
    fn prioriza_reemplazo_aprendido_incluso_sobre_palabra_existente() {
        let mut indice = construir_indice_base();
        let motor = MotorDecision::default();

        indice.registrar_reemplazo_aprendido("qeu", "que", 10);

        match indice.evaluar_palabra_espacio(&motor, "Qeu") {
            DecisionEspacio::Reemplazar {
                correccion,
                confianza,
                ..
            } => {
                assert_eq!(correccion, "Que");
                assert!((confianza - 1.0).abs() < 1e-6);
            }
            otra => panic!("se esperaba reemplazo aprendido 'Que': {otra:?}"),
        }
    }

    #[test]
    fn completado_por_prefijo_tab_es_logaritmico_e_ignora_tildes_futuras() {
        let indice = construir_indice_base();
        let motor = MotorDecision::default();

        let sugerencia = indice
            .sugerir_completado_tab(&motor, "murcie")
            .expect("debe sugerir murciélago");

        assert_eq!(sugerencia.texto, "murciélago");
        assert_eq!(sugerencia.modo, ModoSugerenciaTab::CompletadoPalabraActual);

        // Si el usuario ya escribió la palabra completa, no sugiere lo mismo
        assert!(indice.sugerir_completado_tab(&motor, "murciélago").is_none());
    }
}

#[cfg(test)]
mod pruebas_rendimiento {
    use super::*;
    use crate::lexico_inicial::LEXICO_ESPANOL_INICIAL;
    use std::time::Instant;

    #[test]
    fn cumple_presupuesto_latencia_submilisegundo_en_escala() {
        let mut indice =
            IndiceSymSpell::nuevo(ConfiguracionSymSpell::default()).expect("configuración válida");
        indice.insertar_lote(LEXICO_ESPANOL_INICIAL.iter().copied());

        // Ampliamos el índice con 2,000 términos sintéticos adicionales para medir bajo carga
        for idx in 0..2_000_u64 {
            let palabra = format!("termino_prueba_{idx}");
            indice.insertar_palabra(&palabra, 100 + (idx % 500));
        }

        let motor = MotorDecision::default();
        let entradas = [
            "hpla",
            "cancion",
            "arqitectura",
            "espanol",
            "ahroa",
            "caxa",
            "configuracion",
            "tambien",
        ];

        let inicio = Instant::now();
        let iteraciones = 400_usize;
        for i in 0..iteraciones {
            let muestra = entradas[i % entradas.len()];
            let _ = indice.evaluar_palabra_espacio(&motor, muestra);
            let _ = indice.sugerir_completado_tab(&motor, "config");
        }
        let duracion = inicio.elapsed();
        let promedio_micros = duracion.as_secs_f64() * 1_000_000.0 / (iteraciones as f64);

        println!(
            "[MÉTRICA GLYPH] {iteraciones} ciclos (Espacio + Tab) en {:.2?} -> promedio {:.2} µs/ciclo",
            duracion, promedio_micros
        );

        // Incluso sin optimizaciones (debug), debe mantenerse holgadamente bajo 2,000 µs (2 ms).
        assert!(
            promedio_micros < 2_000.0,
            "latencia promedio excesiva: {promedio_micros:.2} µs"
        );
    }
}

#[cfg(test)]
mod pruebas_casos_reales_espanol {
    use super::*;
    use crate::lexico_inicial::iterar_lexico_espanol_inicial;

    #[test]
    fn corrige_errores_reales_de_escritura_y_mantiene_tab_en_palabras_largas() {
        let mut indice =
            IndiceSymSpell::nuevo(ConfiguracionSymSpell::default()).expect("configuración válida");
        indice.insertar_lote(iterar_lexico_espanol_inicial());
        let motor = MotorDecision::default();

        let casos_esperados = [
            ("funbciona", "funciona"),
            ("lagra", "larga"),
            ("remplaza", "reemplaza"),
            ("aroz", "arroz"),
            ("meroja", "mejora"),
            ("registerado", "registrado"),
            ("gaurdado", "guardado"),
            ("falzo", "falso"),
            ("proposito", "propósito"),
            ("escribi", "escribí"),
            ("corrigio", "corrigió"),
        ];

        for (mal_escrita, esperada) in casos_esperados {
            match indice.evaluar_palabra_espacio(&motor, mal_escrita) {
                DecisionEspacio::Reemplazar { correccion, .. } => {
                    assert_eq!(
                        correccion, esperada,
                        "para '{mal_escrita}' se esperaba '{esperada}', se obtuvo '{correccion}'"
                    );
                }
                otra => panic!(
                    "se esperaba autocorrección para '{mal_escrita}' -> '{esperada}', pero dio: {otra:?}"
                ),
            }
        }

        // Palabra larga bien escrita no se modifica
        assert!(matches!(
            indice.evaluar_palabra_espacio(&motor, "escritorio"),
            DecisionEspacio::NoModificar { .. }
        ));

        // Tab sigue funcionando en tramos avanzados/finales con o sin tilde o desliz final
        for (tramo_final, esperada) in [
            ("configuracion", "configuración"),
            ("configuracio", "configuración"),
            ("implementaci", "implementación"),
            ("implementasio", "implementación"),
            ("caracteristca", "característica"),
        ] {
            let sug = indice
                .sugerir_completado_tab(&motor, tramo_final)
                .unwrap_or_else(|| panic!("debe sugerir cierre para '{tramo_final}'"));
            assert_eq!(
                sug.texto, esperada,
                "en cierre '{tramo_final}' se esperaba '{esperada}', dio '{}'",
                sug.texto
            );
        }

        let tab_con_typo = indice
            .sugerir_completado_tab(&motor, "funbcio")
            .expect("debe mantener sugerencia Tab aun con desliz intermedio");
        assert!(
            normalizar_para_prefijo(&tab_con_typo.texto).starts_with("funcion"),
            "se obtuvo: {}",
            tab_con_typo.texto
        );
    }

    #[test]
    fn supera_bateria_completa_cuatro_bloques_prueba_real() {
        let mut indice =
            IndiceSymSpell::nuevo(ConfiguracionSymSpell::default()).expect("configuración válida");
        indice.insertar_lote(iterar_lexico_espanol_inicial());
        let motor = MotorDecision::default();

        // 1. Todas las palabras mal escritas de los 4 bloques de prueba real
        let errores_esperados = [
            ("queria", "quería"),
            ("aplicasion", "aplicación"),
            ("funbciona", "funciona"),
            ("tambiem", "también"),
            ("remplaza", "reemplaza"),
            ("gustaria", "gustaría"),
            ("resultdo", "resultado"),
            ("aroz", "arroz"),
            ("solucoin", "solución"),
            ("rapida", "rápida"),
            ("meroja", "mejora"),
            ("registerado", "registrado"),
            ("gaurdado", "guardado"),
            ("falzo", "falso"),
            ("dificil", "difícil"),
            ("facil", "fácil"),
            ("autocrrector", "autocorrector"),
        ];

        for (mal, bien) in errores_esperados {
            match indice.evaluar_palabra_espacio(&motor, mal) {
                DecisionEspacio::Reemplazar { correccion, .. } => {
                    assert_eq!(
                        correccion, bien,
                        "en '{mal}' se esperaba '{bien}', pero dio '{correccion}'"
                    );
                }
                otra => panic!("en '{mal}' se esperaba reemplazo a '{bien}', pero dio: {otra:?}"),
            }
        }

        // "mejoar" debe corregirse a una forma válida de mejorar/mejora (sin quedarse sin corregir)
        match indice.evaluar_palabra_espacio(&motor, "mejoar") {
            DecisionEspacio::Reemplazar { correccion, .. } => {
                assert!(
                    correccion == "mejora" || correccion == "mejorar",
                    "corrección inesperada para 'mejoar': {correccion}"
                );
            }
            otra => panic!("'mejoar' debía corregirse y devolvió: {otra:?}"),
        }

        // 2. Ninguna palabra correcta de los 4 bloques debe sufrir falsos positivos
        for palabra_sana in [
            "Ayer",
            "Dame",
            "Hoy",
            "parar",
            "para",
            "letras",
            "palabras",
            "casa",
            "caza",
            "paso",
            "mal",
            "escritorio",
            "arroz",
            "vecino",
            "mejor",
            "sistema",
            "carpeta",
            "claro",
            "momento",
            "buena",
        ] {
            assert_eq!(
                indice.evaluar_palabra_espacio(&motor, palabra_sana),
                DecisionEspacio::NoModificar {
                    motivo: crate::core::decision::MotivoNoModificar::PalabraYaValida
                },
                "falso positivo detectado sobre palabra válida '{palabra_sana}'"
            );
        }
    }

    #[test]
    fn supera_bateria_escritura_humana_rapida_coloquial_y_diacriticos() {
        let mut indice =
            IndiceSymSpell::nuevo(ConfiguracionSymSpell::default()).expect("configuración válida");
        indice.insertar_lote(iterar_lexico_espanol_inicial());
        let motor = MotorDecision::default();

        // 1. Tildes omitidas, condicionales, transposiciones, letras omitidas/duplicadas y Shift sostenido (HOla)
        let correcciones_esperadas = [
            ("cancion", "canción"),
            ("espanol", "español"),
            ("tambien", "también"),
            ("dificil", "difícil"),
            ("rapido", "rápido"),
            ("logica", "lógica"),
            ("numero", "número"),
            ("codigo", "código"),
            ("pagina", "página"),
            ("ultimo", "último"),
            ("unico", "único"),
            ("util", "útil"),
            ("arbol", "árbol"),
            ("telefono", "teléfono"),
            ("camara", "cámara"),
            ("musica", "música"),
            ("analisis", "análisis"),
            ("metodo", "método"),
            ("exito", "éxito"),
            ("epoca", "época"),
            ("habia", "había"),
            ("habian", "habían"),
            ("tenia", "tenía"),
            ("podia", "podía"),
            ("podrian", "podrían"),
            ("estaria", "estaría"),
            ("deberia", "debería"),
            ("tendria", "tendría"),
            ("haria", "haría"),
            ("queria", "quería"),
            ("ademas", "además"),
            ("despues", "después"),
            ("algun", "algún"),
            ("ningun", "ningún"),
            ("segun", "según"),
            ("quizas", "quizás"),
            ("jamas", "jamás"),
            ("aqui", "aquí"),
            ("ahi", "ahí"),
            ("alli", "allí"),
            ("asi", "así"),
            ("corazon", "corazón"),
            ("razon", "razón"),
            ("ahroa", "ahora"),
            ("qeu", "que"),
            ("peude", "puede"),
            ("escrbir", "escribir"),
            ("palbra", "palabra"),
            ("probelma", "problema"),
            ("trbajo", "trabajo"),
            ("cualqueir", "cualquier"),
            ("siemrpe", "siempre"),
            ("nucna", "nunca"),
            ("entocnes", "entonces"),
            ("auqnue", "aunque"),
            ("porqeu", "porque"),
            ("neceisto", "necesito"),
            ("verdadd", "verdad"),
            ("holaa", "hola"),
            ("HOla", "Hola"),
            ("CAncion", "Canción"),
            ("ESpañol", "Español"),
            ("TRabajo", "Trabajo"),
        ];

        for (escrita, esperada) in correcciones_esperadas {
            match indice.evaluar_palabra_espacio(&motor, escrita) {
                DecisionEspacio::Reemplazar { correccion, .. } => {
                    assert_eq!(
                        correccion, esperada,
                        "para '{escrita}' se esperaba '{esperada}', pero dio '{correccion}'"
                    );
                }
                otra => panic!("se esperaba '{esperada}' para '{escrita}', pero dio: {otra:?}"),
            }
        }

        // 2. Ambigüedades simétricas ("buevos" entre huevos/nuevos/buenos, "caxa" entre casa/caza) NO se tocan
        for ambigua in ["buevos", "caxa"] {
            assert_eq!(
                indice.evaluar_palabra_espacio(&motor, ambigua),
                DecisionEspacio::NoModificar {
                    motivo: crate::core::decision::MotivoNoModificar::AmbiguedadDetectada
                },
                "'{ambigua}' es genuinamente ambigua y no debe adivinarse a ciegas"
            );
        }

        // 3. Diacríticos válidos sin tilde, español coloquial y siglas/código NUNCA deben sobrecorregirse
        for palabra_respetada in [
            "mas", "solo", "aun", "si", "tu", "el", "mi", "te", "se", "de", "como", "cuando",
            "donde", "esta", "este", "porfa", "finde", "peli", "compa", "profe", "info", "repo",
            "ok", "vale", "bici", "moto", "foto", "IDs", "IPs", "URLs", "PDFs", "APIs",
            "useEffect", "mi_variable", "100ms", "v2",
        ] {
            assert!(
                matches!(
                    indice.evaluar_palabra_espacio(&motor, palabra_respetada),
                    DecisionEspacio::NoModificar { .. }
                ),
                "no debía modificarse '{palabra_respetada}'"
            );
        }

        // 4. Tab silencioso en artículos/preposiciones cortas y preciso en palabras medianas/largas
        for corta_completa in ["de", "la", "el", "en", "un", "con", "por"] {
            assert!(
                indice.sugerir_completado_tab(&motor, corta_completa).is_none(),
                "Tab no debe estorbar en la palabra corta completa '{corta_completa}'"
            );
        }

        let sug_config = indice
            .sugerir_completado_tab(&motor, "config")
            .expect("debe sugerir para 'config'");
        assert_eq!(sug_config.texto, "configuración");

        let sug_impl = indice
            .sugerir_completado_tab(&motor, "implementaci")
            .expect("debe sugerir cierre para 'implementaci'");
        assert_eq!(sug_impl.texto, "implementación");
    }
}
