import type { TemaGlyph } from "./tipos";

export const temaGrafitoNativo: TemaGlyph = {
  id: "grafito-nativo",
  nombre: "Grafito Nativo",
  materialNativo: "mica",
  fondoRgba: "rgba(22, 24, 29, 0.86)",
  textoPrincipal: "#F3F4F6",
  textoSecundario: "#9CA3AF",
  bordeRgba: "rgba(255, 255, 255, 0.12)",
  acento: "#60A5FA",
  opacidad: 0.92,
  desenfoquePx: 14,
  redondeoPx: 10,
  familiaTipografica:
    'system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", sans-serif',
  tamanoFuentePx: 13,
  mostrarIndicadorTab: true,
};

export const temaPapelClaro: TemaGlyph = {
  id: "papel-claro",
  nombre: "Papel Claro",
  materialNativo: "solido",
  fondoRgba: "rgba(250, 250, 249, 0.96)",
  textoPrincipal: "#18181B",
  textoSecundario: "#52525B",
  bordeRgba: "rgba(24, 24, 27, 0.12)",
  acento: "#2563EB",
  opacidad: 0.96,
  desenfoquePx: 0,
  redondeoPx: 8,
  familiaTipografica:
    'system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", sans-serif',
  tamanoFuentePx: 13,
  mostrarIndicadorTab: true,
};

export const temasPredeterminados: readonly TemaGlyph[] = [
  temaGrafitoNativo,
  temaPapelClaro,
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
