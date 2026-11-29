//! Léxico español embebido (~31,500 formas conjugadas, sustantivos y voces cotidianas)
//! para operación 100 % offline inmediata desde el primer arranque.

const DICCIONARIO_ESPANOL_TSV: &str = include_str!("datos/diccionario_es.txt");

/// Iterador sin asignaciones intermedias sobre todas las entradas `(palabra, frecuencia)`
/// del diccionario base embebido en el ejecutable.
pub fn iterar_lexico_espanol_inicial() -> impl Iterator<Item = (&'static str, u64)> {
    DICCIONARIO_ESPANOL_TSV.lines().filter_map(|linea| {
        let limpia = linea.trim();
        if limpia.is_empty() {
            return None;
        }
        let (palabra, frec_txt) = limpia.split_once('\t')?;
        let frecuencia = frec_txt.parse::<u64>().ok()?;
        Some((palabra, frecuencia))
    })
}

/// Subconjunto ligero para pruebas rápidas de micro-escala.
pub const LEXICO_ESPANOL_INICIAL: &[(&str, u64)] = &[
    ("de", 99_000),
    ("la", 95_000),
    ("que", 92_000),
    ("el", 90_000),
    ("en", 88_000),
    ("hola", 45_000),
    ("gracias", 40_000),
    ("también", 38_000),
    ("ahora", 36_000),
    ("español", 27_000),
    ("configuración", 21_000),
    ("canción", 23_000),
    ("murciélago", 9_000),
    ("arquitectura", 20_000),
];
