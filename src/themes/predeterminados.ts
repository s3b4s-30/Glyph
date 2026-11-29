import type { TemaGlyph } from "./tipos";

export const temaGrafitoNativo: TemaGlyph = {
  id: "grafito-nativo",
  nombre: "Grafito Mica",
  materialNativo: "mica",
  fondoRgba: "rgba(22, 24, 29, 0.88)",
  textoPrincipal: "#F3F4F6",
  textoSecundario: "#9CA3AF",
  bordeRgba: "rgba(255, 255, 255, 0.12)",
  acento: "#60A5FA",
  opacidad: 0.94,
  desenfoquePx: 14,
  redondeoPx: 10,
  familiaTipografica:
    'system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", sans-serif',
  tamanoFuentePx: 13,
  mostrarIndicadorTab: true,
};

export const temaCristalLiquido: TemaGlyph = {
  id: "cristal-liquido",
  nombre: "Cristal Translúcido",
  materialNativo: "acrylic",
  fondoRgba: "rgba(17, 25, 40, 0.74)",
  textoPrincipal: "#F8FAFC",
  textoSecundario: "#CBD5E1",
  bordeRgba: "rgba(148, 163, 184, 0.24)",
  acento: "#38BDF8",
  opacidad: 0.9,
  desenfoquePx: 20,
  redondeoPx: 12,
  familiaTipografica:
    'system-ui, -apple-system, "SF Pro Text", "Segoe UI Variable Text", sans-serif',
  tamanoFuentePx: 13,
  mostrarIndicadorTab: true,
};

export const temaPapelClaro: TemaGlyph = {
  id: "papel-claro",
  nombre: "Papel Sólido",
  materialNativo: "solido",
  fondoRgba: "rgba(250, 250, 249, 0.98)",
  textoPrincipal: "#18181B",
  textoSecundario: "#52525B",
  bordeRgba: "rgba(24, 24, 27, 0.14)",
  acento: "#2563EB",
  opacidad: 0.98,
  desenfoquePx: 0,
  redondeoPx: 8,
  familiaTipografica:
    'system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", sans-serif',
  tamanoFuentePx: 13,
  mostrarIndicadorTab: true,
};

export const temasPredeterminados: readonly TemaGlyph[] = [
  temaGrafitoNativo,
  temaCristalLiquido,
  temaPapelClaro,
];

export const opcionesTipografia: readonly {
  readonly etiqueta: string;
  readonly valor: string;
}[] = [
  {
    etiqueta: "Sistema Nativo (Segoe UI / SF Pro)",
    valor:
      'system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", sans-serif',
  },
  {
    etiqueta: "Sans Geométrica Moderna",
    valor: '"Inter", "Segoe UI", system-ui, sans-serif',
  },
  {
    etiqueta: "Monoespaciada Técnica",
    valor: '"Cascadia Code", "SF Mono", Consolas, monospace',
  },
];

export function aplicarVariablesTema(
  elemento: HTMLElement,
  tema: TemaGlyph,
): void {
  elemento.style.setProperty("--glyph-fondo", tema.fondoRgba);
  elemento.style.setProperty("--glyph-texto", tema.textoPrincipal);
  elemento.style.setProperty("--glyph-texto-secundario", tema.textoSecundario);
  elemento.style.setProperty("--glyph-borde", tema.bordeRgba);
  elemento.style.setProperty("--glyph-acento", tema.acento);
  elemento.style.setProperty("--glyph-opacidad", String(tema.opacidad));
  elemento.style.setProperty("--glyph-desenfoque", `${tema.desenfoquePx}px`);
  elemento.style.setProperty("--glyph-redondeo", `${tema.redondeoPx}px`);
  elemento.style.setProperty("--glyph-fuente", tema.familiaTipografica);
  elemento.style.setProperty(
    "--glyph-tamano-fuente",
    `${tema.tamanoFuentePx}px`,
  );
}
