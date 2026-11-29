import { useEffect, useState } from "react";
import {
  obtenerEstadoInicialPopup,
  suscribirPreferencias,
  suscribirSugerenciaTab,
} from "../services/puenteTauri";
import { aplicarVariablesTema, temaGrafitoNativo, type TemaGlyph } from "../themes";
import type { SugerenciaTab } from "../types/contratos";

export function MiniPopupSugerencia() {
  const [sugerencia, setSugerencia] = useState<SugerenciaTab | null>(null);
  const [tema, setTema] = useState<TemaGlyph>(temaGrafitoNativo);

  useEffect(() => {
    let cancelado = false;
    let cancelarSugerencia: (() => void) | undefined;
    let cancelarPreferencias: (() => void) | undefined;

    void obtenerEstadoInicialPopup().then((inicial) => {
      if (cancelado) {
        return;
      }
      setSugerencia(inicial.sugerencia);
      setTema(inicial.preferencias.tema);
      aplicarVariablesTema(document.documentElement, inicial.preferencias.tema);
    });

    void suscribirSugerenciaTab((nueva) => {
      if (!cancelado) {
        setSugerencia(nueva);
      }
    }).then((fn) => {
      cancelarSugerencia = fn;
    });

    void suscribirPreferencias((nuevasPrefs) => {
      if (!cancelado) {
        setTema(nuevasPrefs.tema);
        aplicarVariablesTema(document.documentElement, nuevasPrefs.tema);
      }
    }).then((fn) => {
      cancelarPreferencias = fn;
    });

    return () => {
      cancelado = true;
      cancelarSugerencia?.();
      cancelarPreferencias?.();
    };
  }, []);

  if (sugerencia === null) {
    return null;
  }

  return (
    <div className="glyph-contenedor-popup">
      <div
        className="glyph-superficie glyph-popup"
        role="status"
        aria-live="polite"
      >
        <span className="glyph-popup-texto">{sugerencia.texto}</span>
        {tema.mostrarIndicadorTab ? (
          <kbd className="glyph-etiqueta-tab">Tab</kbd>
        ) : null}
      </div>
    </div>
  );
}
