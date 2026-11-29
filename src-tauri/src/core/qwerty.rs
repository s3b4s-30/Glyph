//! Mapa geométrico de teclado QWERTY con soporte nativo para español.
//!
//! Modela la disposición física escalonada de las teclas (incluyendo `ñ` en su
//! posición real junto a `l` y `p`) y pondera de forma diferenciada omisiones de
//! tilde/diéresis, errores entre teclas vecinas y transposiciones rápidas de dedos.

/// Posición física bidimensional de una tecla considerando el escalonado real de cada fila.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoordenadaTecla {
    pub fila: f64,
    pub columna: f64,
}

impl CoordenadaTecla {
    #[must_use]
    pub const fn nueva(fila: f64, columna: f64) -> Self {
        Self { fila, columna }
    }

    /// Distancia euclidiana física entre el centro de dos teclas en unidades de tecla.
    #[must_use]
    pub fn distancia_hacia(self, otra: Self) -> f64 {
        let delta_fila = self.fila - otra.fila;
        let delta_columna = self.columna - otra.columna;
        (delta_fila * delta_fila + delta_columna * delta_columna).sqrt()
    }
}

/// Costo de sustituir una vocal sin tilde por su variante acentuada o con diéresis (`a` <-> `á`).
pub const COSTO_CAMBIO_TILDE: f64 = 0.18;

/// Costo reducido para la equivalencia `n` <-> `ñ` (escritura rápida o teclados sin tecla `ñ`).
pub const COSTO_EQUIVALENCIA_ENE: f64 = 0.25;

/// Costo cuando el dedo pulsa una tecla inmediatamente contigua (`distancia <= 1.15`).
pub const COSTO_TECLA_ADYACENTE_DIRECTA: f64 = 0.45;

/// Costo cuando el dedo pulsa una tecla vecina en diagonal cercana (`distancia <= 1.65`).
pub const COSTO_TECLA_ADYACENTE_DIAGONAL: f64 = 0.65;

/// Costo estándar al confundir dos teclas físicamente alejadas.
pub const COSTO_SUSTITUCION_LEJANA: f64 = 1.00;

/// Costo de cruzar dos teclas consecutivas al escribir rápido (ej. `ahroa` -> `ahora`).
pub const COSTO_TRANSPOSICION: f64 = 0.55;

/// Costo de pulsar accidentalmente dos veces seguidas la misma letra o omitir una letra doble (`rr`, `ee`, `cc`).
pub const COSTO_LETRA_DUPLICADA: f64 = 0.45;

/// Costo de borrar un carácter extra producido por rozar una tecla física vecina (`funbciona` -> `funciona`).
pub const COSTO_ROCE_TECLA_VECINA: f64 = 0.50;

/// Costo de invertir dos letras separadas por un carácter intermedio (`meroja` -> `mejora`).
pub const COSTO_METATESIS_CERCANA: f64 = 0.72;

/// Costo de omitir involuntariamente una letra al escribir rápido palabras medianas o largas (`resultdo` -> `resultado`).
pub const COSTO_OMISION_RAPIDA: f64 = 0.72;

/// Costo estándar de insertar en palabras cortas o borrar una letra aislada no vecina.
pub const COSTO_INSERCION_O_BORRADO: f64 = 0.90;

/// Devuelve el carácter base sin tilde ni diéresis para vocales del español,
/// manteniendo diferenciada la letra `ñ` en el plano físico del teclado.
#[must_use]
pub const fn quitar_diacritico_vocal(caracter: char) -> (char, bool) {
    match caracter {
        'á' | 'à' | 'ä' | 'â' => ('a', true),
        'é' | 'è' | 'ë' | 'ê' => ('e', true),
        'í' | 'ì' | 'ï' | 'î' => ('i', true),
        'ó' | 'ò' | 'ö' | 'ô' => ('o', true),
        'ú' | 'ù' | 'ü' | 'û' => ('u', true),
        otro => (otro, false),
    }
}

/// Normaliza una cadena a minúsculas eliminando tildes/diéresis en vocales y
/// equiparando `ñ` -> `n` para comparaciones rápidas de prefijo en sugerencias `Tab`.
#[must_use]
pub fn normalizar_para_prefijo(texto: &str) -> String {
    texto
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match quitar_diacritico_vocal(c).0 {
            'ñ' => 'n',
            base => base,
        })
        .collect()
}

/// Obtiene las coordenadas físicas de una tecla en distribución QWERTY en español.
///
/// Las filas incorporan el desplazamiento horizontal real del hardware:
/// - Fila superior (`q`..`p`): desplazamiento `0.0`
/// - Fila central (`a`..`ñ`): desplazamiento `+0.25`
/// - Fila inferior (`z`..`m`): desplazamiento `+0.75`
#[must_use]
pub const fn coordenada_tecla_qwerty(caracter_base_minuscula: char) -> Option<CoordenadaTecla> {
    match caracter_base_minuscula {
        // Fila 0: superior alfabética
        'q' => Some(CoordenadaTecla::nueva(0.0, 0.0)),
        'w' => Some(CoordenadaTecla::nueva(0.0, 1.0)),
        'e' => Some(CoordenadaTecla::nueva(0.0, 2.0)),
        'r' => Some(CoordenadaTecla::nueva(0.0, 3.0)),
        't' => Some(CoordenadaTecla::nueva(0.0, 4.0)),
        'y' => Some(CoordenadaTecla::nueva(0.0, 5.0)),
        'u' => Some(CoordenadaTecla::nueva(0.0, 6.0)),
        'i' => Some(CoordenadaTecla::nueva(0.0, 7.0)),
        'o' => Some(CoordenadaTecla::nueva(0.0, 8.0)),
        'p' => Some(CoordenadaTecla::nueva(0.0, 9.0)),

        // Fila 1: guía central (desplazamiento +0.25, incluye 'ñ' a la derecha de 'l')
        'a' => Some(CoordenadaTecla::nueva(1.0, 0.25)),
        's' => Some(CoordenadaTecla::nueva(1.0, 1.25)),
        'd' => Some(CoordenadaTecla::nueva(1.0, 2.25)),
        'f' => Some(CoordenadaTecla::nueva(1.0, 3.25)),
        'g' => Some(CoordenadaTecla::nueva(1.0, 4.25)),
        'h' => Some(CoordenadaTecla::nueva(1.0, 5.25)),
        'j' => Some(CoordenadaTecla::nueva(1.0, 6.25)),
        'k' => Some(CoordenadaTecla::nueva(1.0, 7.25)),
        'l' => Some(CoordenadaTecla::nueva(1.0, 8.25)),
        'ñ' => Some(CoordenadaTecla::nueva(1.0, 9.25)),

        // Fila 2: inferior alfabética (desplazamiento +0.75)
        'z' => Some(CoordenadaTecla::nueva(2.0, 0.75)),
        'x' => Some(CoordenadaTecla::nueva(2.0, 1.75)),
        'c' => Some(CoordenadaTecla::nueva(2.0, 2.75)),
        'v' => Some(CoordenadaTecla::nueva(2.0, 3.75)),
        'b' => Some(CoordenadaTecla::nueva(2.0, 4.75)),
        'n' => Some(CoordenadaTecla::nueva(2.0, 5.75)),
        'm' => Some(CoordenadaTecla::nueva(2.0, 6.75)),

        _ => None,
    }
}

/// Calcula la distancia física euclidiana entre dos caracteres en el teclado QWERTY,
/// ignorando mayúsculas y tildes sobre vocales.
#[must_use]
pub fn distancia_fisica_teclas(origen: char, destino: char) -> Option<f64> {
    let min_origen = origen.to_lowercase().next()?;
    let min_destino = destino.to_lowercase().next()?;
    let (base_origen, _) = quitar_diacritico_vocal(min_origen);
    let (base_destino, _) = quitar_diacritico_vocal(min_destino);

    let coord_a = coordenada_tecla_qwerty(base_origen)?;
    let coord_b = coordenada_tecla_qwerty(base_destino)?;
    Some(coord_a.distancia_hacia(coord_b))
}

/// Costo ponderado de sustituir `origen` por `destino` teniendo en cuenta
/// tildes del español, equivalencia `n`/`ñ` y proximidad física en QWERTY.
#[must_use]
pub fn costo_sustitucion_qwerty(origen: char, destino: char) -> f64 {
    let Some(min_origen) = origen.to_lowercase().next() else {
        return COSTO_SUSTITUCION_LEJANA;
    };
    let Some(min_destino) = destino.to_lowercase().next() else {
        return COSTO_SUSTITUCION_LEJANA;
    };

    if min_origen == min_destino {
        return 0.0;
    }

    if (min_origen == 'n' && min_destino == 'ñ') || (min_origen == 'ñ' && min_destino == 'n') {
        return COSTO_EQUIVALENCIA_ENE;
    }

    let (base_origen, diacritico_origen) = quitar_diacritico_vocal(min_origen);
    let (base_destino, diacritico_destino) = quitar_diacritico_vocal(min_destino);

    if base_origen == base_destino {
        return COSTO_CAMBIO_TILDE;
    }

    let costo_ortografico_espanol = match (base_origen, base_destino) {
        ('b', 'v') | ('v', 'b') => Some(0.30),
        ('s', 'z') | ('z', 's') | ('c', 'z') | ('z', 'c') | ('c', 's') | ('s', 'c') => Some(0.35),
        ('g', 'j') | ('j', 'g') => Some(0.40),
        ('y', 'i') | ('i', 'y') => Some(0.42),
        _ => None,
    };

    let recargo_diacritico = if diacritico_origen != diacritico_destino {
        0.10
    } else {
        0.0
    };

    let costo_fisico = match (
        coordenada_tecla_qwerty(base_origen),
        coordenada_tecla_qwerty(base_destino),
    ) {
        (Some(coord_a), Some(coord_b)) => {
            let distancia = coord_a.distancia_hacia(coord_b);
            if distancia <= 1.15 {
                (COSTO_TECLA_ADYACENTE_DIRECTA + recargo_diacritico).min(COSTO_SUSTITUCION_LEJANA)
            } else if distancia <= 1.65 {
                (COSTO_TECLA_ADYACENTE_DIAGONAL + recargo_diacritico).min(COSTO_SUSTITUCION_LEJANA)
            } else {
                COSTO_SUSTITUCION_LEJANA
            }
        }
        _ => COSTO_SUSTITUCION_LEJANA,
    };

    match costo_ortografico_espanol {
        Some(ortografico) => (ortografico + recargo_diacritico).min(costo_fisico),
        None => costo_fisico,
    }
}

#[must_use]
fn son_teclas_vecinas_cercanas(a: char, b: char) -> bool {
    distancia_fisica_teclas(a, b).is_some_and(|d| d <= 1.25)
}

/// Calcula la distancia de edición Damerau-Levenshtein extendida y ponderada por
/// geometría QWERTY y ortografía del español entre una palabra escrita y una candidata.
///
/// Utiliza cuatro filas deslizantes sobre la pila para palabras de hasta 31 caracteres
/// (cero asignaciones dinámicas de matriz en el camino crítico de escritura).
#[must_use]
pub fn distancia_edicion_qwerty(escrita: &str, candidata: &str) -> f64 {
    const CAPACIDAD_PILA: usize = 32;

    let mut origen_pila = ['\0'; CAPACIDAD_PILA];
    let mut destino_pila = ['\0'; CAPACIDAD_PILA];

    let n_estimado = escrita.chars().count();
    let m_estimado = candidata.chars().count();

    if n_estimado < CAPACIDAD_PILA && m_estimado < CAPACIDAD_PILA {
        let mut n = 0;
        for c in escrita.chars().flat_map(char::to_lowercase) {
            if n >= CAPACIDAD_PILA {
                return distancia_edicion_qwerty_heap(escrita, candidata);
            }
            origen_pila[n] = c;
            n += 1;
        }

        let mut m = 0;
        for c in candidata.chars().flat_map(char::to_lowercase) {
            if m >= CAPACIDAD_PILA {
                return distancia_edicion_qwerty_heap(escrita, candidata);
            }
            destino_pila[m] = c;
            m += 1;
        }

        if n == 0 {
            return (m as f64) * COSTO_INSERCION_O_BORRADO;
        }
        if m == 0 {
            return (n as f64) * COSTO_INSERCION_O_BORRADO;
        }

        let mut fila_trasantepenultima = [0.0_f64; CAPACIDAD_PILA + 1];
        let mut fila_antepenultima = [0.0_f64; CAPACIDAD_PILA + 1];
        let mut fila_anterior = [0.0_f64; CAPACIDAD_PILA + 1];
        let mut fila_actual = [0.0_f64; CAPACIDAD_PILA + 1];

        for (j, celda) in fila_anterior.iter_mut().enumerate().take(m + 1).skip(1) {
            *celda = (j as f64) * COSTO_INSERCION_O_BORRADO;
        }

        for i in 1..=n {
            let costo_borrado_borde = if i > 1 && origen_pila[i - 1] == origen_pila[i - 2] {
                COSTO_LETRA_DUPLICADA
            } else {
                COSTO_INSERCION_O_BORRADO
            };
            fila_actual[0] = fila_anterior[0] + costo_borrado_borde;

            let es_roce_vecino = (i > 1 && son_teclas_vecinas_cercanas(origen_pila[i - 1], origen_pila[i - 2]))
                || (i < n && son_teclas_vecinas_cercanas(origen_pila[i - 1], origen_pila[i]));

            for j in 1..=m {
                let costo_sust = costo_sustitucion_qwerty(origen_pila[i - 1], destino_pila[j - 1]);
                let costo_borrado = if i > 1
                    && origen_pila[i - 1] == origen_pila[i - 2]
                    && origen_pila[i - 1] == destino_pila[j - 1]
                {
                    COSTO_LETRA_DUPLICADA
                } else if es_roce_vecino {
                    COSTO_ROCE_TECLA_VECINA
                } else {
                    COSTO_INSERCION_O_BORRADO
                };

                let costo_insercion = if j > 1
                    && destino_pila[j - 1] == destino_pila[j - 2]
                    && origen_pila[i - 1] == destino_pila[j - 1]
                {
                    COSTO_LETRA_DUPLICADA
                } else if n >= 5 {
                    COSTO_OMISION_RAPIDA
                } else {
                    COSTO_INSERCION_O_BORRADO
                };

                let eliminar = fila_anterior[j] + costo_borrado;
                let insertar = fila_actual[j - 1] + costo_insercion;
                let sustituir = fila_anterior[j - 1] + costo_sust;

                let mut mejor = eliminar.min(insertar).min(sustituir);

                if i > 1
                    && j > 1
                    && origen_pila[i - 1] == destino_pila[j - 2]
                    && origen_pila[i - 2] == destino_pila[j - 1]
                    && origen_pila[i - 1] != origen_pila[i - 2]
                {
                    let transponer = fila_antepenultima[j - 2] + COSTO_TRANSPOSICION;
                    mejor = mejor.min(transponer);
                }

                if i > 2
                    && j > 2
                    && origen_pila[i - 1] == destino_pila[j - 3]
                    && origen_pila[i - 2] == destino_pila[j - 2]
                    && origen_pila[i - 3] == destino_pila[j - 1]
                    && origen_pila[i - 1] != origen_pila[i - 3]
                {
                    let metatesis = fila_trasantepenultima[j - 3] + COSTO_METATESIS_CERCANA;
                    mejor = mejor.min(metatesis);
                }

                fila_actual[j] = mejor;
            }

            fila_trasantepenultima[..=m].copy_from_slice(&fila_antepenultima[..=m]);
            fila_antepenultima[..=m].copy_from_slice(&fila_anterior[..=m]);
            fila_anterior[..=m].copy_from_slice(&fila_actual[..=m]);
        }

        return fila_anterior[m];
    }

    distancia_edicion_qwerty_heap(escrita, candidata)
}

fn distancia_edicion_qwerty_heap(escrita: &str, candidata: &str) -> f64 {
    let origen: Vec<char> = escrita.chars().flat_map(char::to_lowercase).collect();
    let destino: Vec<char> = candidata.chars().flat_map(char::to_lowercase).collect();

    let n = origen.len();
    let m = destino.len();

    if n == 0 {
        return (m as f64) * COSTO_INSERCION_O_BORRADO;
    }
    if m == 0 {
        return (n as f64) * COSTO_INSERCION_O_BORRADO;
    }

    let columnas = m + 1;
    let mut matriz = vec![0.0_f64; (n + 1) * columnas];

    for i in 1..=n {
        let costo_borrado = if i > 1 && origen[i - 1] == origen[i - 2] {
            COSTO_LETRA_DUPLICADA
        } else {
            COSTO_INSERCION_O_BORRADO
        };
        matriz[i * columnas] = matriz[(i - 1) * columnas] + costo_borrado;
    }

    for (j, celda) in matriz.iter_mut().enumerate().take(m + 1).skip(1) {
        *celda = (j as f64) * COSTO_INSERCION_O_BORRADO;
    }

    for i in 1..=n {
        for j in 1..=m {
            let costo_sust = costo_sustitucion_qwerty(origen[i - 1], destino[j - 1]);

            let costo_borrado = if i > 1
                && origen[i - 1] == origen[i - 2]
                && origen[i - 1] == destino[j - 1]
            {
                COSTO_LETRA_DUPLICADA
            } else {
                COSTO_INSERCION_O_BORRADO
            };

            let eliminar = matriz[(i - 1) * columnas + j] + costo_borrado;
            let insertar = matriz[i * columnas + (j - 1)] + COSTO_INSERCION_O_BORRADO;
            let sustituir = matriz[(i - 1) * columnas + (j - 1)] + costo_sust;

            let mut mejor = eliminar.min(insertar).min(sustituir);

            if i > 1
                && j > 1
                && origen[i - 1] == destino[j - 2]
                && origen[i - 2] == destino[j - 1]
                && origen[i - 1] != origen[i - 2]
            {
                let transponer = matriz[(i - 2) * columnas + (j - 2)] + COSTO_TRANSPOSICION;
                mejor = mejor.min(transponer);
            }

            matriz[i * columnas + j] = mejor;
        }
    }

    matriz[n * columnas + m]
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn detecta_vecindad_fisica_incluyendo_ene_espanola() {
        let dist_o_p = distancia_fisica_teclas('o', 'p').expect("coordenadas válidas");
        let dist_l_ene = distancia_fisica_teclas('l', 'ñ').expect("coordenadas válidas");
        let dist_p_ene = distancia_fisica_teclas('p', 'ñ').expect("coordenadas válidas");
        let dist_a_p = distancia_fisica_teclas('a', 'p').expect("coordenadas válidas");

        assert!((dist_o_p - 1.0).abs() < 1e-6);
        assert!((dist_l_ene - 1.0).abs() < 1e-6);
        assert!(dist_p_ene < 1.10);
        assert!(dist_a_p > 8.0);
    }

    #[test]
    fn asigna_menor_costo_a_tilde_y_tecla_vecina_que_a_tecla_lejana() {
        let costo_tilde = costo_sustitucion_qwerty('o', 'ó');
        let costo_ene = costo_sustitucion_qwerty('n', 'ñ');
        let costo_vecina = costo_sustitucion_qwerty('o', 'p');
        let costo_lejana = costo_sustitucion_qwerty('o', 'z');

        assert!(costo_tilde < costo_ene);
        assert!(costo_ene < costo_vecina);
        assert!(costo_vecina < costo_lejana);
    }

    #[test]
    fn pondera_correctamente_errores_tipicos_de_escritura_rapida() {
        // Omisión de tilde en español: costo mínimo
        let dist_cancion = distancia_edicion_qwerty("cancion", "canción");
        assert!((dist_cancion - COSTO_CAMBIO_TILDE).abs() < 1e-6);

        // Tecla vecina ('p' junto a 'o') vs tecla lejana ('z' lejos de 'o')
        let dist_vecina = distancia_edicion_qwerty("hpla", "hola");
        let dist_lejana = distancia_edicion_qwerty("hzla", "hola");
        assert!(dist_vecina < dist_lejana);

        // Transposición de dos dedos consecutivos
        let dist_transposicion = distancia_edicion_qwerty("ahroa", "ahora");
        assert!((dist_transposicion - COSTO_TRANSPOSICION).abs() < 1e-6);

        // Doble pulsación accidental de la misma tecla
        let dist_duplicada = distancia_edicion_qwerty("holaa", "hola");
        assert!(dist_duplicada < COSTO_INSERCION_O_BORRADO);
    }
}
