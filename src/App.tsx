import { MiniPopupSugerencia } from "./components/MiniPopupSugerencia";
import { PanelAjustes } from "./components/PanelAjustes";

type TipoVista = "popup" | "ajustes";

function obtenerVistaActiva(): TipoVista {
  const parametros = new URLSearchParams(window.location.search);
  return parametros.get("vista") === "popup" ? "popup" : "ajustes";
}

export function App() {
  const vista = obtenerVistaActiva();
  return vista === "popup" ? <MiniPopupSugerencia /> : <PanelAjustes />;
}
