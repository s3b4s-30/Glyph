import { useEffect } from "react";
import { aplicarVariablesTema, temaGrafitoNativo } from "./themes";

type TipoVista = "popup" | "ajustes";

function obtenerVistaActiva(): TipoVista {
  const parametros = new URLSearchParams(window.location.search);
  return parametros.get("vista") === "popup" ? "popup" : "ajustes";
}

export function App() {
  const vista = obtenerVistaActiva();

  useEffect(() => {
    aplicarVariablesTema(document.documentElement, temaGrafitoNativo);
  }, []);

  if (vista === "popup") {
    return (
      <div className="glyph-superficie glyph-popup" role="status" aria-live="polite">
        <span>sugerencia</span>
        {temaGrafitoNativo.mostrarIndicadorTab ? (
          <kbd className="glyph-etiqueta-tab">Tab</kbd>
        ) : null}
      </div>
    );
  }

  return (
    <main className="glyph-superficie glyph-panel-ajustes">
      <h1>Glyph</h1>
      <p>Panel de configuración y diccionario local bajo demanda.</p>
    </main>
  );
}
