export type MaterialNativo =
  | "solido"
  | "mica"
  | "acrylic"
  | "liquid-glass";

export interface TemaGlyph {
  readonly id: string;
  readonly nombre: string;
  readonly materialNativo: MaterialNativo;
  readonly fondoRgba: string;
  readonly textoPrincipal: string;
  readonly textoSecundario: string;
  readonly bordeRgba: string;
  readonly acento: string;
  readonly opacidad: number;
  readonly desenfoquePx: number;
  readonly redondeoPx: number;
  readonly familiaTipografica: string;
  readonly tamanoFuentePx: number;
  readonly mostrarIndicadorTab: boolean;
}
