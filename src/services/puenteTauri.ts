import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { temaGrafitoNativo } from "../themes";
import type {
  EstadoInicialPopup,
  PreferenciasUsuario,
  ResumenImportacion,
  ResumenPanelDatos,
  SugerenciaTab,
} from "../types/contratos";

export const EVENTO_SUGERENCIA_TAB = "glyph://sugerencia-tab";
export const EVENTO_PREFERENCIAS = "glyph://preferencias-actualizadas";

function estaEnEntornoTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const preferenciasRespaldo: PreferenciasUsuario = {
  autocorreccionActiva: true,
  tema: temaGrafitoNativo,
};

export async function obtenerEstadoInicialPopup(): Promise<EstadoInicialPopup> {
  if (!estaEnEntornoTauri()) {
    return {
      sugerencia: {
        texto: "murciélago",
        modo: "CompletadoPalabraActual",
        confianza: 0.92,
      },
      preferencias: preferenciasRespaldo,
    };
  }
  return invoke<EstadoInicialPopup>("obtener_estado_inicial_popup");
}

export async function obtenerResumenPanel(): Promise<ResumenPanelDatos> {
  if (!estaEnEntornoTauri()) {
    return {
      preferencias: preferenciasRespaldo,
      totalLexicoActivo: 32556,
      diccionarioPersonal: [],
      reemplazosAprendidos: [],
      rechazos: [],
      bigramas: [],
    };
  }
  return invoke<ResumenPanelDatos>("obtener_resumen_panel");
}

export async function guardarPreferenciasUsuario(
  preferencias: PreferenciasUsuario,
): Promise<void> {
  if (!estaEnEntornoTauri()) {
    return;
  }
  await invoke("guardar_preferencias_usuario", { preferencias });
}

export async function alternarMotorAutocorreccion(
  activo: boolean,
): Promise<PreferenciasUsuario> {
  if (!estaEnEntornoTauri()) {
    return { ...preferenciasRespaldo, autocorreccionActiva: activo };
  }
  return invoke<PreferenciasUsuario>("alternar_motor_autocorreccion", {
    activo,
  });
}

export async function agregarPalabraDiccionario(
  palabra: string,
): Promise<void> {
  if (!estaEnEntornoTauri()) {
    return;
  }
  await invoke("agregar_palabra_diccionario", { palabra });
}

export async function agregarReemplazoPersonal(
  palabraEscrita: string,
  palabraPreferida: string,
): Promise<void> {
  if (!estaEnEntornoTauri()) {
    return;
  }
  await invoke("agregar_reemplazo_personal", {
    palabraEscrita,
    palabraPreferida,
  });
}

export async function exportarConocimientoJson(): Promise<string> {
  if (!estaEnEntornoTauri()) {
    return JSON.stringify({ version_formato: 1 }, null, 2);
  }
  return invoke<string>("exportar_conocimiento_json");
}

export async function exportarConocimientoArchivo(
  rutaDestino: string,
): Promise<void> {
  if (!estaEnEntornoTauri()) {
    return;
  }
  await invoke("exportar_conocimiento_archivo", { rutaDestino });
}

export async function importarConocimientoJson(
  contenidoJson: string,
  fusionar: boolean,
): Promise<ResumenImportacion> {
  if (!estaEnEntornoTauri()) {
    return {
      palabras_procesadas: 0,
      reemplazos_procesados: 0,
      rechazos_procesados: 0,
      bigramas_procesados: 0,
    };
  }
  return invoke<ResumenImportacion>("importar_conocimiento_json", {
    contenidoJson,
    fusionar,
  });
}

export async function importarConocimientoArchivo(
  rutaOrigen: string,
  fusionar: boolean,
): Promise<ResumenImportacion> {
  if (!estaEnEntornoTauri()) {
    return {
      palabras_procesadas: 0,
      reemplazos_procesados: 0,
      rechazos_procesados: 0,
      bigramas_procesados: 0,
    };
  }
  return invoke<ResumenImportacion>("importar_conocimiento_archivo", {
    rutaOrigen,
    fusionar,
  });
}

export async function suscribirSugerenciaTab(
  manejador: (sugerencia: SugerenciaTab | null) => void,
): Promise<UnlistenFn> {
  if (!estaEnEntornoTauri()) {
    return () => {};
  }
  return listen<SugerenciaTab | null>(EVENTO_SUGERENCIA_TAB, (evento) => {
    manejador(evento.payload);
  });
}

export async function suscribirPreferencias(
  manejador: (preferencias: PreferenciasUsuario) => void,
): Promise<UnlistenFn> {
  if (!estaEnEntornoTauri()) {
    return () => {};
  }
  return listen<PreferenciasUsuario>(EVENTO_PREFERENCIAS, (evento) => {
    manejador(evento.payload);
  });
}
