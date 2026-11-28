//! Capa 1: Núcleo lingüístico y de persistencia 100 % multiplataforma de Glyph.
//!
//! Este módulo no depende de Tauri ni de APIs de Windows o macOS. Contiene la
//! geometría del teclado QWERTY, el índice en memoria SymSpell, el motor de
//! decisión para `Espacio` y `Tab`, el almacén local SQLite y el coordinador
//! adaptativo de aprendizaje por reemplazo.

pub mod almacen_sqlite;
pub mod aprendizaje;
pub mod decision;
pub mod error;
pub mod qwerty;
pub mod symspell;

pub use almacen_sqlite::{
    AlmacenSqlite, EntradaBigrama, EntradaLexica, ModoImportacion, PaqueteConocimiento,
    ParReemplazo, RechazoCorreccion, ResumenImportacion, VERSION_FORMATO_PORTABILIDAD,
};
pub use aprendizaje::{EventoAprendizaje, MotorAutocorreccion, ResultadoEspacio};
pub use decision::{
    CandidataLexica, ConfiguracionDecision, DecisionEspacio, ModoSugerenciaTab, MotivoNoModificar,
    MotorDecision, SugerenciaTab,
};
pub use error::ErrorNucleo;
pub use qwerty::{
    coordenada_tecla_qwerty, costo_sustitucion_qwerty, distancia_edicion_qwerty,
    distancia_fisica_teclas, normalizar_para_prefijo, CoordenadaTecla,
};
pub use symspell::{ConfiguracionSymSpell, IndiceSymSpell};
