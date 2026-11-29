//! Estado compartido de ejecución y preferencias visuales persistentes de Glyph.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};

use crate::core::{
    AlmacenSqlite, ConfiguracionDecision, ConfiguracionSymSpell, ErrorNucleo, MotorAutocorreccion,
    SugerenciaTab,
};
use crate::lexico_inicial::LEXICO_ESPANOL_INICIAL;
use crate::platform::MaterialNativo;

const NOMBRE_ARCHIVO_SQLITE: &str = "glyph.sqlite";
const NOMBRE_ARCHIVO_PREFERENCIAS: &str = "preferencias.json";

/// Configuración de tema sincronizada entre el motor nativo y `src/themes/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfiguracionTema {
    pub id: String,
    pub nombre: String,
    pub material_nativo: String,
    pub fondo_rgba: String,
    pub texto_principal: String,
    pub texto_secundario: String,
    pub borde_rgba: String,
    pub acento: String,
    pub opacidad: f64,
    pub desenfoque_px: u32,
    pub redondeo_px: u32,
    pub familia_tipografica: String,
    pub tamano_fuente_px: u32,
    pub mostrar_indicador_tab: bool,
}

impl Default for ConfiguracionTema {
    fn default() -> Self {
        Self {
            id: "grafito-nativo".to_string(),
            nombre: "Grafito Nativo".to_string(),
            material_nativo: "mica".to_string(),
            fondo_rgba: "rgba(22, 24, 29, 0.86)".to_string(),
            texto_principal: "#F3F4F6".to_string(),
            texto_secundario: "#9CA3AF".to_string(),
            borde_rgba: "rgba(255, 255, 255, 0.12)".to_string(),
            acento: "#60A5FA".to_string(),
            opacidad: 0.92,
            desenfoque_px: 14,
            redondeo_px: 10,
            familia_tipografica:
                "system-ui, -apple-system, \"Segoe UI Variable Text\", \"Segoe UI\", sans-serif"
                    .to_string(),
            tamano_fuente_px: 13,
            mostrar_indicador_tab: true,
        }
    }
}

impl ConfiguracionTema {
    #[must_use]
    pub fn a_material_plataforma(&self) -> MaterialNativo {
        match self.material_nativo.as_str() {
            "mica" => MaterialNativo::Mica,
            "acrylic" => MaterialNativo::Acrylic,
            "liquid-glass" => MaterialNativo::LiquidGlass,
            _ => MaterialNativo::Solido,
        }
    }
}

/// Preferencias generales persistidas localmente fuera del repositorio Git.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferenciasUsuario {
    pub autocorreccion_activa: bool,
    pub tema: ConfiguracionTema,
}

impl Default for PreferenciasUsuario {
    fn default() -> Self {
        Self {
            autocorreccion_activa: true,
            tema: ConfiguracionTema::default(),
        }
    }
}

/// Contenedor seguro entre hilos para el ciclo de vida en segundo plano de Tauri.
pub struct EstadoAplicacion {
    pub motor: Mutex<MotorAutocorreccion>,
    pub preferencias: RwLock<PreferenciasUsuario>,
    pub ultima_sugerencia_popup: RwLock<Option<SugerenciaTab>>,
    pub motor_activo: Arc<AtomicBool>,
    pub bandera_tab_activa: Arc<AtomicBool>,
    pub salida_autorizada: AtomicBool,
    ruta_preferencias: PathBuf,
}

impl EstadoAplicacion {
    pub fn inicializar_en_directorio(directorio_datos: &Path) -> Result<Arc<Self>, ErrorNucleo> {
        fs::create_dir_all(directorio_datos)?;

        let ruta_sqlite = directorio_datos.join(NOMBRE_ARCHIVO_SQLITE);
        let ruta_preferencias = directorio_datos.join(NOMBRE_ARCHIVO_PREFERENCIAS);

        let preferencias = cargar_preferencias_o_predeterminadas(&ruta_preferencias);
        let activo_inicial = preferencias.autocorreccion_activa;

        let almacen = AlmacenSqlite::abrir_en_archivo(&ruta_sqlite)?;
        let motor = MotorAutocorreccion::nuevo(
            almacen,
            ConfiguracionSymSpell::default(),
            ConfiguracionDecision::default(),
            LEXICO_ESPANOL_INICIAL.iter().copied(),
        )?;

        Ok(Arc::new(Self {
            motor: Mutex::new(motor),
            preferencias: RwLock::new(preferencias),
            ultima_sugerencia_popup: RwLock::new(None),
            motor_activo: Arc::new(AtomicBool::new(activo_inicial)),
            bandera_tab_activa: Arc::new(AtomicBool::new(false)),
            salida_autorizada: AtomicBool::new(false),
            ruta_preferencias,
        }))
    }

    pub fn guardar_preferencias(&self, nuevas: PreferenciasUsuario) -> Result<(), String> {
        let json = serde_json::to_string_pretty(&nuevas)
            .map_err(|e| format!("No se pudieron serializar las preferencias: {e}"))?;

        if let Some(padre) = self.ruta_preferencias.parent() {
            fs::create_dir_all(padre)
                .map_err(|e| format!("No se pudo preparar la carpeta local de datos: {e}"))?;
        }

        fs::write(&self.ruta_preferencias, json)
            .map_err(|e| format!("No se pudo guardar preferencias.json: {e}"))?;

        self.motor_activo
            .store(nuevas.autocorreccion_activa, Ordering::Release);
        if !nuevas.autocorreccion_activa {
            self.bandera_tab_activa.store(false, Ordering::Release);
        }

        let mut guardia = self
            .preferencias
            .write()
            .map_err(|_| "Estado de preferencias bloqueado".to_string())?;
        *guardia = nuevas;
        Ok(())
    }

    pub fn obtener_preferencias(&self) -> Result<PreferenciasUsuario, String> {
        self.preferencias
            .read()
            .map(|p| p.clone())
            .map_err(|_| "No se pudo leer el estado de preferencias".to_string())
    }
}

fn cargar_preferencias_o_predeterminadas(ruta: &Path) -> PreferenciasUsuario {
    let Ok(contenido) = fs::read_to_string(ruta) else {
        return PreferenciasUsuario::default();
    };
    serde_json::from_str(&contenido).unwrap_or_default()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn persiste_preferencias_y_traduce_material_nativo_correctamente() {
        let marca = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("reloj")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("glyph_estado_{marca}"));

        let estado = EstadoAplicacion::inicializar_en_directorio(&dir).expect("inicializar estado");
        let mut prefs = estado.obtener_preferencias().expect("leer preferencias");
        assert_eq!(prefs.tema.a_material_plataforma(), MaterialNativo::Mica);

        prefs.autocorreccion_activa = false;
        prefs.tema.material_nativo = "liquid-glass".to_string();
        assert_eq!(
            prefs.tema.a_material_plataforma(),
            MaterialNativo::LiquidGlass
        );

        estado
            .guardar_preferencias(prefs.clone())
            .expect("guardar preferencias");
        assert!(!estado.motor_activo.load(Ordering::Acquire));

        let estado_reabierto =
            EstadoAplicacion::inicializar_en_directorio(&dir).expect("reabrir desde disco");
        assert_eq!(
            estado_reabierto
                .obtener_preferencias()
                .expect("releer disco"),
            prefs
        );

        drop(estado);
        drop(estado_reabierto);
        let _ = fs::remove_dir_all(&dir);
    }
}
