//! Capa 1: Núcleo lingüístico 100 % multiplataforma de Glyph.
//!
//! Este módulo no depende de Tauri ni de APIs de Windows o macOS. Contiene la
//! geometría del teclado QWERTY, el índice en memoria SymSpell y el motor
//! determinista de decisión para `Espacio` y `Tab`.

pub mod decision;
pub mod error;
pub mod qwerty;
pub mod symspell;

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
