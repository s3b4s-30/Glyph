//! Almacén persistente local en SQLite y motor de portabilidad (`.json` y `.sqlite`).
//!
//! Gestiona cuatro dimensiones del conocimiento adaptativo del usuario de forma
//! 100 % offline y con presupuesto acotado de memoria (`cache_size = -2000` ~ 2 MB):
//! 1. `diccionario_personal`: palabras propias o validadas y sus frecuencias de uso.
//! 2. `reemplazos_aprendidos`: pares `(palabra_escrita -> palabra_preferida)` aprendidos
//!    cuando el usuario corrige o deshace una autocorrección, o cargados desde semilla.
//! 3. `rechazos_autocorreccion`: correcciones deshechas explícitamente para inhibirlas.
//! 4. `bigramas`: pares contextuales `(palabra_anterior -> palabra_actual)` para `Tab`.

use std::fs;
use std::path::Path;
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{params, Connection, Transaction};
use serde::{Deserialize, Serialize};

use super::decision::CandidataLexica;
use super::error::ErrorNucleo;

pub const VERSION_FORMATO_PORTABILIDAD: u32 = 1;

const fn version_formato_actual() -> u32 {
    VERSION_FORMATO_PORTABILIDAD
}

const fn frecuencia_por_defecto() -> u64 {
    1
}

const fn verdadero_por_defecto() -> bool {
    true
}

/// Entrada del léxico personal o de frecuencias aprendidas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntradaLexica {
    pub palabra: String,
    #[serde(default = "frecuencia_por_defecto")]
    pub frecuencia: u64,
    #[serde(default = "verdadero_por_defecto")]
    pub es_personal: bool,
}

/// Par `(palabra_escrita -> palabra_preferida)` aprendido o cargado desde semilla.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParReemplazo {
    pub palabra_escrita: String,
    pub palabra_preferida: String,
    #[serde(default = "frecuencia_por_defecto")]
    pub frecuencia: u64,
}

/// Registro de una autocorrección rechazada por el usuario (`Backspace` / `Ctrl+Z`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RechazoCorreccion {
    pub palabra_escrita: String,
    pub correccion_rechazada: String,
    #[serde(default = "frecuencia_por_defecto")]
    pub veces: u64,
}

/// Transición contextual `palabra_anterior -> palabra_actual` aprendida al escribir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntradaBigrama {
    pub palabra_anterior: String,
    pub palabra_actual: String,
    #[serde(default = "frecuencia_por_defecto")]
    pub frecuencia: u64,
}

/// Paquete portátil completo o archivo semilla parcial (`.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaqueteConocimiento {
    #[serde(default = "version_formato_actual")]
    pub version_formato: u32,
    #[serde(default)]
    pub diccionario_personal: Vec<EntradaLexica>,
    #[serde(default)]
    pub reemplazos_aprendidos: Vec<ParReemplazo>,
    #[serde(default)]
    pub rechazos: Vec<RechazoCorreccion>,
    #[serde(default)]
    pub bigramas: Vec<EntradaBigrama>,
}

impl Default for PaqueteConocimiento {
    fn default() -> Self {
        Self {
            version_formato: VERSION_FORMATO_PORTABILIDAD,
            diccionario_personal: Vec::new(),
            reemplazos_aprendidos: Vec::new(),
            rechazos: Vec::new(),
            bigramas: Vec::new(),
        }
    }
}

/// Estrategia al importar conocimiento externo o un archivo semilla inicial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModoImportacion {
    /// Conserva el conocimiento actual y suma las frecuencias entrantes.
    Fusionar,
    /// Sustituye por completo las tablas actuales de forma transaccional.
    ReemplazarTodo,
}

/// Conteo auditable de registros aplicados tras una importación.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumenImportacion {
    pub palabras_procesadas: usize,
    pub reemplazos_procesados: usize,
    pub rechazos_procesados: usize,
    pub bigramas_procesados: usize,
}

/// Almacén SQLite local para aprendizaje adaptativo y portabilidad offline.
#[derive(Debug)]
pub struct AlmacenSqlite {
    conexion: Connection,
}

impl AlmacenSqlite {
    /// Crea una base de datos efímera en RAM (ideal para pruebas rápidas y aisladas).
    pub fn abrir_en_memoria() -> Result<Self, ErrorNucleo> {
        let conexion = Connection::open_in_memory()?;
        Self::inicializar_conexion(conexion, false)
    }

    /// Abre o crea la base de datos SQLite local en la ruta indicada.
    pub fn abrir_en_archivo(ruta: impl AsRef<Path>) -> Result<Self, ErrorNucleo> {
        let ruta_ref = ruta.as_ref();
        if let Some(carpeta_padre) = ruta_ref.parent() {
            if !carpeta_padre.as_os_str().is_empty() {
                fs::create_dir_all(carpeta_padre)?;
            }
        }
        let conexion = Connection::open(ruta_ref)?;
        Self::inicializar_conexion(conexion, true)
    }

    fn inicializar_conexion(conexion: Connection, habilitar_wal: bool) -> Result<Self, ErrorNucleo> {
        if habilitar_wal {
            conexion.pragma_update(None, "journal_mode", "WAL")?;
        }
        conexion.pragma_update(None, "synchronous", "NORMAL")?;
        conexion.pragma_update(None, "foreign_keys", "ON")?;
        // Limita la caché de páginas de SQLite a ~2 MB para proteger la huella de RAM.
        conexion.pragma_update(None, "cache_size", -2000)?;

        conexion.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS metadatos_esquema (
                clave TEXT PRIMARY KEY,
                valor TEXT NOT NULL
            );

            INSERT OR IGNORE INTO metadatos_esquema (clave, valor)
            VALUES ('version_esquema', '1');

            CREATE TABLE IF NOT EXISTS diccionario_personal (
                palabra TEXT PRIMARY KEY,
                frecuencia INTEGER NOT NULL CHECK (frecuencia >= 1),
                es_personal INTEGER NOT NULL DEFAULT 1,
                actualizado_en INTEGER NOT NULL DEFAULT (unixepoch())
            );

            CREATE TABLE IF NOT EXISTS reemplazos_aprendidos (
                palabra_escrita TEXT NOT NULL,
                palabra_preferida TEXT NOT NULL,
                frecuencia INTEGER NOT NULL DEFAULT 1 CHECK (frecuencia >= 1),
                actualizado_en INTEGER NOT NULL DEFAULT (unixepoch()),
                PRIMARY KEY (palabra_escrita, palabra_preferida)
            );

            CREATE INDEX IF NOT EXISTS idx_reemplazos_por_escrita
                ON reemplazos_aprendidos (palabra_escrita, frecuencia DESC, actualizado_en DESC);

            CREATE TABLE IF NOT EXISTS rechazos_autocorreccion (
                palabra_escrita TEXT NOT NULL,
                correccion_rechazada TEXT NOT NULL,
                veces INTEGER NOT NULL DEFAULT 1 CHECK (veces >= 1),
                actualizado_en INTEGER NOT NULL DEFAULT (unixepoch()),
                PRIMARY KEY (palabra_escrita, correccion_rechazada)
            );

            CREATE TABLE IF NOT EXISTS bigramas (
                palabra_anterior TEXT NOT NULL,
                palabra_actual TEXT NOT NULL,
                frecuencia INTEGER NOT NULL DEFAULT 1 CHECK (frecuencia >= 1),
                actualizado_en INTEGER NOT NULL DEFAULT (unixepoch()),
                PRIMARY KEY (palabra_anterior, palabra_actual)
            );

            CREATE INDEX IF NOT EXISTS idx_bigramas_por_anterior
                ON bigramas (palabra_anterior, frecuencia DESC);
            ",
        )?;

        Ok(Self { conexion })
    }

    /// Registra o incrementa la frecuencia de una palabra en el diccionario local.
    pub fn registrar_uso_palabra(
        &self,
        palabra: &str,
        incremento: u64,
        es_personal: bool,
    ) -> Result<(), ErrorNucleo> {
        let Some(limpia) = normalizar_minusculas_no_vacia(palabra) else {
            return Ok(());
        };
        let delta = convertir_frecuencia_sql(incremento.max(1));
        let marca_personal = i32::from(es_personal);

        self.conexion.execute(
            "
            INSERT INTO diccionario_personal (palabra, frecuencia, es_personal, actualizado_en)
            VALUES (?1, ?2, ?3, unixepoch())
            ON CONFLICT(palabra) DO UPDATE SET
                frecuencia = diccionario_personal.frecuencia + excluded.frecuencia,
                es_personal = MAX(diccionario_personal.es_personal, excluded.es_personal),
                actualizado_en = unixepoch()
            ",
            params![limpia, delta, marca_personal],
        )?;
        Ok(())
    }

    /// Registra o refuerza un par aprendido `(palabra_escrita -> palabra_preferida)`.
    pub fn registrar_reemplazo(
        &self,
        palabra_escrita: &str,
        palabra_preferida: &str,
        incremento: u64,
    ) -> Result<(), ErrorNucleo> {
        let Some(origen) = normalizar_minusculas_no_vacia(palabra_escrita) else {
            return Ok(());
        };
        let Some(destino) = normalizar_minusculas_no_vacia(palabra_preferida) else {
            return Ok(());
        };

        if origen == destino {
            return self.registrar_uso_palabra(&destino, incremento, true);
        }

        let delta = convertir_frecuencia_sql(incremento.max(1));

        self.conexion.execute(
            "
            INSERT INTO reemplazos_aprendidos (palabra_escrita, palabra_preferida, frecuencia, actualizado_en)
            VALUES (?1, ?2, ?3, unixepoch())
            ON CONFLICT(palabra_escrita, palabra_preferida) DO UPDATE SET
                frecuencia = reemplazos_aprendidos.frecuencia + excluded.frecuencia,
                actualizado_en = unixepoch()
            ",
            params![origen, destino, delta],
        )?;

        // Asegura que la palabra destino forme parte del léxico activo del usuario.
        self.registrar_uso_palabra(&destino, incremento, true)?;
        Ok(())
    }

    /// Registra que el usuario deshizo o rechazó `correccion_rechazada` para `palabra_escrita`.
    pub fn registrar_rechazo(
        &self,
        palabra_escrita: &str,
        correccion_rechazada: &str,
        incremento: u64,
    ) -> Result<(), ErrorNucleo> {
        let Some(origen) = normalizar_minusculas_no_vacia(palabra_escrita) else {
            return Ok(());
        };
        let Some(rechazada) = normalizar_minusculas_no_vacia(correccion_rechazada) else {
            return Ok(());
        };

        let delta = convertir_frecuencia_sql(incremento.max(1));

        self.conexion.execute(
            "
            INSERT INTO rechazos_autocorreccion (palabra_escrita, correccion_rechazada, veces, actualizado_en)
            VALUES (?1, ?2, ?3, unixepoch())
            ON CONFLICT(palabra_escrita, correccion_rechazada) DO UPDATE SET
                veces = rechazos_autocorreccion.veces + excluded.veces,
                actualizado_en = unixepoch()
            ",
            params![origen, rechazada, delta],
        )?;
        Ok(())
    }

    /// Registra o incrementa la frecuencia del bigrama `(palabra_anterior -> palabra_actual)`.
    pub fn registrar_bigrama(
        &self,
        palabra_anterior: &str,
        palabra_actual: &str,
        incremento: u64,
    ) -> Result<(), ErrorNucleo> {
        let Some(anterior) = normalizar_minusculas_no_vacia(palabra_anterior) else {
            return Ok(());
        };
        let Some(actual) = normalizar_minusculas_no_vacia(palabra_actual) else {
            return Ok(());
        };

        let delta = convertir_frecuencia_sql(incremento.max(1));

        self.conexion.execute(
            "
            INSERT INTO bigramas (palabra_anterior, palabra_actual, frecuencia, actualizado_en)
            VALUES (?1, ?2, ?3, unixepoch())
            ON CONFLICT(palabra_anterior, palabra_actual) DO UPDATE SET
                frecuencia = bigramas.frecuencia + excluded.frecuencia,
                actualizado_en = unixepoch()
            ",
            params![anterior, actual, delta],
        )?;
        Ok(())
    }

    /// Devuelve todas las palabras almacenadas en el diccionario local.
    pub fn obtener_diccionario_personal(&self) -> Result<Vec<EntradaLexica>, ErrorNucleo> {
        let mut consulta = self.conexion.prepare(
            "SELECT palabra, frecuencia, es_personal
             FROM diccionario_personal
             ORDER BY frecuencia DESC, palabra ASC",
        )?;

        let filas = consulta.query_map([], |fila| {
            let palabra: String = fila.get(0)?;
            let frecuencia_raw: i64 = fila.get(1)?;
            let personal_raw: i32 = fila.get(2)?;
            Ok(EntradaLexica {
                palabra,
                frecuencia: u64::try_from(frecuencia_raw).unwrap_or(1),
                es_personal: personal_raw != 0,
            })
        })?;

        filas
            .collect::<Result<Vec<_>, _>>()
            .map_err(ErrorNucleo::from)
    }

    /// Devuelve el reemplazo preferido dominante por cada `palabra_escrita`.
    pub fn obtener_reemplazos_dominantes(&self) -> Result<Vec<ParReemplazo>, ErrorNucleo> {
        let mut consulta = self.conexion.prepare(
            "
            SELECT r.palabra_escrita, r.palabra_preferida, r.frecuencia
            FROM reemplazos_aprendidos r
            WHERE r.palabra_preferida = (
                SELECT sub.palabra_preferida
                FROM reemplazos_aprendidos sub
                WHERE sub.palabra_escrita = r.palabra_escrita
                ORDER BY sub.frecuencia DESC, sub.actualizado_en DESC, sub.palabra_preferida ASC
                LIMIT 1
            )
            ORDER BY r.frecuencia DESC, r.palabra_escrita ASC
            ",
        )?;

        let filas = consulta.query_map([], |fila| {
            let palabra_escrita: String = fila.get(0)?;
            let palabra_preferida: String = fila.get(1)?;
            let frecuencia_raw: i64 = fila.get(2)?;
            Ok(ParReemplazo {
                palabra_escrita,
                palabra_preferida,
                frecuencia: u64::try_from(frecuencia_raw).unwrap_or(1),
            })
        })?;

        filas
            .collect::<Result<Vec<_>, _>>()
            .map_err(ErrorNucleo::from)
    }

    /// Devuelve el historial completo de pares de reemplazo aprendidos.
    pub fn obtener_todos_los_reemplazos(&self) -> Result<Vec<ParReemplazo>, ErrorNucleo> {
        let mut consulta = self.conexion.prepare(
            "SELECT palabra_escrita, palabra_preferida, frecuencia
             FROM reemplazos_aprendidos
             ORDER BY frecuencia DESC, palabra_escrita ASC, palabra_preferida ASC",
        )?;

        let filas = consulta.query_map([], |fila| {
            Ok(ParReemplazo {
                palabra_escrita: fila.get(0)?,
                palabra_preferida: fila.get(1)?,
                frecuencia: u64::try_from(fila.get::<_, i64>(2)?).unwrap_or(1),
            })
        })?;

        filas
            .collect::<Result<Vec<_>, _>>()
            .map_err(ErrorNucleo::from)
    }

    /// Devuelve todos los pares `(palabra_escrita, correccion_rechazada)`.
    pub fn obtener_rechazos(&self) -> Result<Vec<RechazoCorreccion>, ErrorNucleo> {
        let mut consulta = self.conexion.prepare(
            "SELECT palabra_escrita, correccion_rechazada, veces
             FROM rechazos_autocorreccion
             ORDER BY veces DESC, palabra_escrita ASC",
        )?;

        let filas = consulta.query_map([], |fila| {
            Ok(RechazoCorreccion {
                palabra_escrita: fila.get(0)?,
                correccion_rechazada: fila.get(1)?,
                veces: u64::try_from(fila.get::<_, i64>(2)?).unwrap_or(1),
            })
        })?;

        filas
            .collect::<Result<Vec<_>, _>>()
            .map_err(ErrorNucleo::from)
    }

    /// Devuelve todos los bigramas almacenados para exportación portátil.
    pub fn obtener_todos_los_bigramas(&self) -> Result<Vec<EntradaBigrama>, ErrorNucleo> {
        let mut consulta = self.conexion.prepare(
            "SELECT palabra_anterior, palabra_actual, frecuencia
             FROM bigramas
             ORDER BY frecuencia DESC, palabra_anterior ASC, palabra_actual ASC",
        )?;

        let filas = consulta.query_map([], |fila| {
            Ok(EntradaBigrama {
                palabra_anterior: fila.get(0)?,
                palabra_actual: fila.get(1)?,
                frecuencia: u64::try_from(fila.get::<_, i64>(2)?).unwrap_or(1),
            })
        })?;

        filas
            .collect::<Result<Vec<_>, _>>()
            .map_err(ErrorNucleo::from)
    }

    /// Consulta las palabras siguientes más frecuentes tras `palabra_anterior`
    /// para alimentar la sugerencia única `Tab` por bigrama.
    pub fn obtener_candidatas_bigrama(
        &self,
        palabra_anterior: &str,
        limite: usize,
    ) -> Result<Vec<CandidataLexica>, ErrorNucleo> {
        let Some(anterior) = normalizar_minusculas_no_vacia(palabra_anterior) else {
            return Ok(Vec::new());
        };
        let tope = i64::try_from(limite.max(1)).unwrap_or(16);

        let mut consulta = self.conexion.prepare(
            "SELECT palabra_actual, frecuencia
             FROM bigramas
             WHERE palabra_anterior = ?1
             ORDER BY frecuencia DESC, palabra_actual ASC
             LIMIT ?2",
        )?;

        let filas = consulta.query_map(params![anterior, tope], |fila| {
            let palabra: String = fila.get(0)?;
            let frec_raw: i64 = fila.get(1)?;
            Ok(CandidataLexica::nueva(
                palabra,
                u64::try_from(frec_raw).unwrap_or(1),
            ))
        })?;

        filas
            .collect::<Result<Vec<_>, _>>()
            .map_err(ErrorNucleo::from)
    }

    /// Construye un `PaqueteConocimiento` completo listo para serializarse.
    pub fn exportar_paquete(&self) -> Result<PaqueteConocimiento, ErrorNucleo> {
        Ok(PaqueteConocimiento {
            version_formato: VERSION_FORMATO_PORTABILIDAD,
            diccionario_personal: self.obtener_diccionario_personal()?,
            reemplazos_aprendidos: self.obtener_todos_los_reemplazos()?,
            rechazos: self.obtener_rechazos()?,
            bigramas: self.obtener_todos_los_bigramas()?,
        })
    }

    /// Serializa todo el conocimiento aprendido a una cadena JSON legible.
    pub fn exportar_json(&self) -> Result<String, ErrorNucleo> {
        let paquete = self.exportar_paquete()?;
        serde_json::to_string_pretty(&paquete).map_err(ErrorNucleo::from)
    }

    /// Guarda todo el conocimiento aprendido en un archivo `.json` portátil.
    pub fn exportar_archivo_json(&self, ruta_destino: impl AsRef<Path>) -> Result<(), ErrorNucleo> {
        let ruta_ref = ruta_destino.as_ref();
        if let Some(padre) = ruta_ref.parent() {
            if !padre.as_os_str().is_empty() {
                fs::create_dir_all(padre)?;
            }
        }
        let json = self.exportar_json()?;
        fs::write(ruta_ref, json)?;
        Ok(())
    }

    /// Importa un `PaqueteConocimiento` (o semilla parcial) dentro de una transacción atómica.
    pub fn importar_paquete(
        &mut self,
        paquete: &PaqueteConocimiento,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        if paquete.version_formato == 0 || paquete.version_formato > VERSION_FORMATO_PORTABILIDAD {
            return Err(ErrorNucleo::FormatoPortabilidadInvalido(format!(
                "versión {} no soportada (máxima soportada: {})",
                paquete.version_formato, VERSION_FORMATO_PORTABILIDAD
            )));
        }

        let transaccion = self.conexion.transaction()?;

        if modo == ModoImportacion::ReemplazarTodo {
            transaccion.execute_batch(
                "
                DELETE FROM diccionario_personal;
                DELETE FROM reemplazos_aprendidos;
                DELETE FROM rechazos_autocorreccion;
                DELETE FROM bigramas;
                ",
            )?;
        }

        let resumen = aplicar_paquete_en_transaccion(&transaccion, paquete)?;
        transaccion.commit()?;
        Ok(resumen)
    }

    /// Importa desde una cadena JSON (paquete exportado o archivo semilla `*-seed.json`).
    pub fn importar_json(
        &mut self,
        contenido_json: &str,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        let paquete: PaqueteConocimiento = serde_json::from_str(contenido_json)?;
        self.importar_paquete(&paquete, modo)
    }

    /// Lee e importa un archivo `.json` o `*-seed.json` desde disco.
    pub fn importar_archivo_json(
        &mut self,
        ruta_origen: impl AsRef<Path>,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        let contenido = fs::read_to_string(ruta_origen)?;
        self.importar_json(&contenido, modo)
    }

    /// Exporta una copia consistente de la base de datos hacia un archivo `.sqlite`
    /// usando el motor nativo de respaldo en caliente de SQLite.
    pub fn exportar_archivo_sqlite(
        &self,
        ruta_destino: impl AsRef<Path>,
    ) -> Result<(), ErrorNucleo> {
        let ruta_ref = ruta_destino.as_ref();
        if let Some(padre) = ruta_ref.parent() {
            if !padre.as_os_str().is_empty() {
                fs::create_dir_all(padre)?;
            }
        }
        if ruta_ref.exists() {
            fs::remove_file(ruta_ref)?;
        }

        let mut conexion_destino = Connection::open(ruta_ref)?;
        {
            let respaldo = Backup::new(&self.conexion, &mut conexion_destino)?;
            respaldo.run_to_completion(128, Duration::from_millis(5), None)?;
        }
        Ok(())
    }

    /// Importa o fusiona conocimiento desde otro archivo `.sqlite` portátil.
    pub fn importar_archivo_sqlite(
        &mut self,
        ruta_origen: impl AsRef<Path>,
        modo: ModoImportacion,
    ) -> Result<ResumenImportacion, ErrorNucleo> {
        let ruta_ref = ruta_origen.as_ref();
        if !ruta_ref.exists() {
            return Err(ErrorNucleo::FormatoPortabilidadInvalido(
                "el archivo SQLite de origen no existe".to_string(),
            ));
        }

        let almacen_externo = Self::abrir_en_archivo(ruta_ref)?;
        let paquete = almacen_externo.exportar_paquete()?;
        self.importar_paquete(&paquete, modo)
    }
}

fn aplicar_paquete_en_transaccion(
    tx: &Transaction<'_>,
    paquete: &PaqueteConocimiento,
) -> Result<ResumenImportacion, ErrorNucleo> {
    let mut resumen = ResumenImportacion::default();

    for entrada in &paquete.diccionario_personal {
        let Some(palabra) = normalizar_minusculas_no_vacia(&entrada.palabra) else {
            continue;
        };
        let frec = convertir_frecuencia_sql(entrada.frecuencia.max(1));
        let personal = i32::from(entrada.es_personal);
        tx.execute(
            "
            INSERT INTO diccionario_personal (palabra, frecuencia, es_personal, actualizado_en)
            VALUES (?1, ?2, ?3, unixepoch())
            ON CONFLICT(palabra) DO UPDATE SET
                frecuencia = diccionario_personal.frecuencia + excluded.frecuencia,
                es_personal = MAX(diccionario_personal.es_personal, excluded.es_personal),
                actualizado_en = unixepoch()
            ",
            params![palabra, frec, personal],
        )?;
        resumen.palabras_procesadas += 1;
    }

    for par in &paquete.reemplazos_aprendidos {
        let Some(origen) = normalizar_minusculas_no_vacia(&par.palabra_escrita) else {
            continue;
        };
        let Some(destino) = normalizar_minusculas_no_vacia(&par.palabra_preferida) else {
            continue;
        };
        let frec = convertir_frecuencia_sql(par.frecuencia.max(1));

        if origen != destino {
            tx.execute(
                "
                INSERT INTO reemplazos_aprendidos (palabra_escrita, palabra_preferida, frecuencia, actualizado_en)
                VALUES (?1, ?2, ?3, unixepoch())
                ON CONFLICT(palabra_escrita, palabra_preferida) DO UPDATE SET
                    frecuencia = reemplazos_aprendidos.frecuencia + excluded.frecuencia,
                    actualizado_en = unixepoch()
                ",
                params![origen, destino, frec],
            )?;
        }

        tx.execute(
            "
            INSERT INTO diccionario_personal (palabra, frecuencia, es_personal, actualizado_en)
            VALUES (?1, ?2, 1, unixepoch())
            ON CONFLICT(palabra) DO UPDATE SET
                frecuencia = diccionario_personal.frecuencia + excluded.frecuencia,
                es_personal = 1,
                actualizado_en = unixepoch()
            ",
            params![destino, frec],
        )?;
        resumen.reemplazos_procesados += 1;
    }

    for rechazo in &paquete.rechazos {
        let Some(origen) = normalizar_minusculas_no_vacia(&rechazo.palabra_escrita) else {
            continue;
        };
        let Some(rechazada) = normalizar_minusculas_no_vacia(&rechazo.correccion_rechazada) else {
            continue;
        };
        let veces = convertir_frecuencia_sql(rechazo.veces.max(1));
        tx.execute(
            "
            INSERT INTO rechazos_autocorreccion (palabra_escrita, correccion_rechazada, veces, actualizado_en)
            VALUES (?1, ?2, ?3, unixepoch())
            ON CONFLICT(palabra_escrita, correccion_rechazada) DO UPDATE SET
                veces = rechazos_autocorreccion.veces + excluded.veces,
                actualizado_en = unixepoch()
            ",
            params![origen, rechazada, veces],
        )?;
        resumen.rechazos_procesados += 1;
    }

    for bigrama in &paquete.bigramas {
        let Some(anterior) = normalizar_minusculas_no_vacia(&bigrama.palabra_anterior) else {
            continue;
        };
        let Some(actual) = normalizar_minusculas_no_vacia(&bigrama.palabra_actual) else {
            continue;
        };
        let frec = convertir_frecuencia_sql(bigrama.frecuencia.max(1));
        tx.execute(
            "
            INSERT INTO bigramas (palabra_anterior, palabra_actual, frecuencia, actualizado_en)
            VALUES (?1, ?2, ?3, unixepoch())
            ON CONFLICT(palabra_anterior, palabra_actual) DO UPDATE SET
                frecuencia = bigramas.frecuencia + excluded.frecuencia,
                actualizado_en = unixepoch()
            ",
            params![anterior, actual, frec],
        )?;
        resumen.bigramas_procesados += 1;
    }

    Ok(resumen)
}

fn normalizar_minusculas_no_vacia(texto: &str) -> Option<String> {
    let recorte = texto.trim();
    if recorte.is_empty() {
        return None;
    }
    Some(recorte.chars().flat_map(char::to_lowercase).collect())
}

fn convertir_frecuencia_sql(valor: u64) -> i64 {
    i64::try_from(valor).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn fusiona_frecuencias_y_elige_reemplazo_dominante() {
        let mut almacen = AlmacenSqlite::abrir_en_memoria().expect("base en memoria");

        almacen
            .registrar_reemplazo("habia", "habla", 1)
            .expect("primer par");
        almacen
            .registrar_reemplazo("habia", "había", 3)
            .expect("segundo par dominante");

        let dominantes = almacen
            .obtener_reemplazos_dominantes()
            .expect("consultar dominantes");
        assert_eq!(dominantes.len(), 1);
        assert_eq!(dominantes[0].palabra_preferida, "había");
        assert_eq!(dominantes[0].frecuencia, 3);

        // Exportar a JSON y reimportar en modo Fusionar duplica las frecuencias
        let json = almacen.exportar_json().expect("exportar JSON");
        almacen
            .importar_json(&json, ModoImportacion::Fusionar)
            .expect("fusionar JSON");

        let dominantes_fusionados = almacen
            .obtener_reemplazos_dominantes()
            .expect("consultar tras fusión");
        assert_eq!(dominantes_fusionados[0].frecuencia, 6);
    }

    #[test]
    fn rechaza_paquetes_con_version_desconocida_sin_alterar_datos() {
        let mut almacen = AlmacenSqlite::abrir_en_memoria().expect("base en memoria");
        almacen
            .registrar_uso_palabra("elytras", 10, true)
            .expect("insertar palabra");

        let resultado = almacen.importar_json(
            r#"{ "version_formato": 99, "diccionario_personal": [] }"#,
            ModoImportacion::ReemplazarTodo,
        );
        assert!(matches!(
            resultado,
            Err(ErrorNucleo::FormatoPortabilidadInvalido(_))
        ));

        let diccionario = almacen
            .obtener_diccionario_personal()
            .expect("datos intactos");
        assert_eq!(diccionario.len(), 1);
        assert_eq!(diccionario[0].palabra, "elytras");
    }
}
