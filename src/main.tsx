import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./styles/base.css";

const contenedorRaiz = document.getElementById("raiz");

if (contenedorRaiz !== null) {
  createRoot(contenedorRaiz).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
