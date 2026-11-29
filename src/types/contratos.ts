import type { TemaGlyph } from "../themes";

export type ModoSugerenciaTab =
  | "CompletadoPalabraActual"
  | "PrediccionSiguientePalabra";

export interface SugerenciaTab {
  readonly texto: string;
  readonly modo: ModoSugerenciaTab;
  readonly confianza: number;
}

export interface PreferenciasUsuario {
  readonly autocorreccionActiva: boolean;
  readonly tema: TemaGlyph;
}

export interface EstadoInicialPopup {
  readonly sugerencia: SugerenciaTab | null;
  readonly preferencias: PreferenciasUsuario;
}

export interface EntradaLexica {
  readonly palabra: string;
  readonly frecuencia: number;
  readonly es_personal: boolean;
}

export interface ParReemplazo {
  readonly palabra_escrita: string;
  readonly palabra_preferida: string;
  readonly frecuencia: number;
}

export interface RechazoCorreccion {
  readonly palabra_escrita: string;
  readonly correccion_rechazada: string;
  readonly veces: number;
}

export interface EntradaBigrama {
  readonly palabra_anterior: string;
  readonly palabra_actual: string;
  readonly frecuencia: number;
}

export interface ResumenImportacion {
  readonly palabras_procesadas: number;
  readonly reemplazos_procesados: number;
  readonly rechazos_procesados: number;
  readonly bigramas_procesados: number;
}

export interface ResumenPanelDatos {
  readonly preferencias: PreferenciasUsuario;
  readonly totalLexicoActivo: number;
  readonly diccionarioPersonal: readonly EntradaLexica[];
  readonly reemplazosAprendidos: readonly ParReemplazo[];
  readonly rechazos: readonly RechazoCorreccion[];
  readonly bigramas: readonly EntradaBigrama[];
}
