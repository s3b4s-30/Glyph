import {
  useCallback,
  useEffect,
  useState,
  type ChangeEvent,
  type FormEvent,
} from "react";
import {
  agregarPalabraDiccionario,
  agregarReemplazoPersonal,
  alternarMotorAutocorreccion,
  exportarConocimientoArchivo,
  exportarConocimientoJson,
  guardarPreferenciasUsuario,
  importarConocimientoArchivo,
  importarConocimientoJson,
  obtenerResumenPanel,
  suscribirPreferencias,
} from "../services/puenteTauri";
import {
  aplicarVariablesTema,
  opcionesTipografia,
  temaGrafitoNativo,
  temasPredeterminados,
  type MaterialNativo,
  type TemaGlyph,
} from "../themes";
import type { ResumenPanelDatos } from "../types/contratos";

type SeccionActiva = "apariencia" | "aprendizaje" | "portabilidad";

const estadoInicialPanel: ResumenPanelDatos = {
  preferencias: {
    autocorreccionActiva: true,
    tema: temaGrafitoNativo,
  },
  totalLexicoActivo: 0,
  diccionarioPersonal: [],
  reemplazosAprendidos: [],
  rechazos: [],
  bigramas: [],
};

export function PanelAjustes() {
  const [datos, setDatos] = useState<ResumenPanelDatos>(estadoInicialPanel);
  const [seccion, setSeccion] = useState<SeccionActiva>("apariencia");
  const [mensajeEstado, setMensajeEstado] = useState<string>("");

  const [nuevaPalabra, setNuevaPalabra] = useState<string>("");
  const [origenReemplazo, setOrigenReemplazo] = useState<string>("");
  const [destinoReemplazo, setDestinoReemplazo] = useState<string>("");

  const [modoFusionar, setModoFusionar] = useState<boolean>(true);
  const [rutaArchivoExportar, setRutaArchivoExportar] = useState<string>("");
  const [rutaArchivoImportar, setRutaArchivoImportar] = useState<string>("");

  const recargarDatos = useCallback(async () => {
    try {
      const resumen = await obtenerResumenPanel();
      setDatos(resumen);
      aplicarVariablesTema(document.documentElement, resumen.preferencias.tema);
    } catch (error) {
      setMensajeEstado(`Error al cargar datos locales: ${String(error)}`);
    }
  }, []);

  useEffect(() => {
    void recargarDatos();
    let desuscribir: (() => void) | undefined;

    void suscribirPreferencias((nuevasPrefs) => {
      setDatos((prev) => ({ ...prev, preferencias: nuevasPrefs }));
      aplicarVariablesTema(document.documentElement, nuevasPrefs.tema);
    }).then((fn) => {
      desuscribir = fn;
    });

    return () => {
      desuscribir?.();
    };
  }, [recargarDatos]);

  async function aplicarCambioTema(nuevoTema: TemaGlyph): Promise<void> {
    const nuevasPreferencias = {
      ...datos.preferencias,
      tema: nuevoTema,
    };
    setDatos((prev) => ({ ...prev, preferencias: nuevasPreferencias }));
    aplicarVariablesTema(document.documentElement, nuevoTema);

    try {
      await guardarPreferenciasUsuario(nuevasPreferencias);
      setMensajeEstado("Apariencia actualizada en vivo.");
    } catch (error) {
      setMensajeEstado(`No se pudo guardar el tema: ${String(error)}`);
    }
  }

  async function manejarAlternarMotor(): Promise<void> {
    const siguienteEstado = !datos.preferencias.autocorreccionActiva;
    try {
      const prefs = await alternarMotorAutocorreccion(siguienteEstado);
      setDatos((prev) => ({ ...prev, preferencias: prefs }));
      setMensajeEstado(
        siguienteEstado
          ? "Autocorrección activa en segundo plano."
          : "Autocorrección en pausa.",
      );
    } catch (error) {
      setMensajeEstado(`Error al cambiar estado del motor: ${String(error)}`);
    }
  }

  async function manejarAgregarPalabra(
    evento: FormEvent<HTMLFormElement>,
  ): Promise<void> {
    evento.preventDefault();
    if (nuevaPalabra.trim().length === 0) {
      return;
    }
    try {
      await agregarPalabraDiccionario(nuevaPalabra);
      setNuevaPalabra("");
      await recargarDatos();
      setMensajeEstado("Palabra añadida al diccionario personal.");
    } catch (error) {
      setMensajeEstado(String(error));
    }
  }

  async function manejarAgregarReemplazo(
    evento: FormEvent<HTMLFormElement>,
  ): Promise<void> {
    evento.preventDefault();
    if (
      origenReemplazo.trim().length === 0 ||
      destinoReemplazo.trim().length === 0
    ) {
      return;
    }
    try {
      await agregarReemplazoPersonal(origenReemplazo, destinoReemplazo);
      setOrigenReemplazo("");
      setDestinoReemplazo("");
      await recargarDatos();
      setMensajeEstado("Reemplazo preferido guardado en SQLite y memoria.");
    } catch (error) {
      setMensajeEstado(String(error));
    }
  }

  async function manejarDescargarJson(): Promise<void> {
    try {
      const json = await exportarConocimientoJson();
      const archivo = new Blob([json], { type: "application/json" });
      const url = URL.createObjectURL(archivo);
      const enlace = document.createElement("a");
      enlace.href = url;
      enlace.download = "glyph-conocimiento.json";
      enlace.click();
      URL.revokeObjectURL(url);
      setMensajeEstado("Paquete JSON generado correctamente.");
    } catch (error) {
      setMensajeEstado(`Error al exportar JSON: ${String(error)}`);
    }
  }

  async function manejarCargaArchivoJsonLocal(
    evento: ChangeEvent<HTMLInputElement>,
  ): Promise<void> {
    const archivo = evento.target.files?.[0];
    if (!archivo) {
      return;
    }
    try {
      const texto = await archivo.text();
      const resumen = await importarConocimientoJson(texto, modoFusionar);
      await recargarDatos();
      setMensajeEstado(
        `Importación completada: ${resumen.palabras_procesadas} palabras, ${resumen.reemplazos_procesados} reemplazos y ${resumen.bigramas_procesados} bigramas.`,
      );
    } catch (error) {
      setMensajeEstado(`Error al importar archivo JSON: ${String(error)}`);
    } finally {
      evento.target.value = "";
    }
  }

  async function manejarExportarPorRuta(
    evento: FormEvent<HTMLFormElement>,
  ): Promise<void> {
    evento.preventDefault();
    if (rutaArchivoExportar.trim().length === 0) {
      return;
    }
    try {
      await exportarConocimientoArchivo(rutaArchivoExportar);
      setMensajeEstado(`Conocimiento exportado en: ${rutaArchivoExportar}`);
    } catch (error) {
      setMensajeEstado(`Error al exportar en disco: ${String(error)}`);
    }
  }

  async function manejarImportarPorRuta(
    evento: FormEvent<HTMLFormElement>,
  ): Promise<void> {
    evento.preventDefault();
    if (rutaArchivoImportar.trim().length === 0) {
      return;
    }
    try {
      const resumen = await importarConocimientoArchivo(
        rutaArchivoImportar,
        modoFusionar,
      );
      await recargarDatos();
      setMensajeEstado(
        `Archivo cargado (${resumen.palabras_procesadas} palabras, ${resumen.reemplazos_procesados} reemplazos, ${resumen.bigramas_procesados} bigramas).`,
      );
    } catch (error) {
      setMensajeEstado(`Error al importar desde ruta: ${String(error)}`);
    }
  }

  const temaActual = datos.preferencias.tema;

  return (
    <div className="glyph-superficie glyph-panel-ajustes">
      <header className="glyph-cabecera">
        <div>
          <h1 className="glyph-titulo">Glyph</h1>
          <p className="glyph-subtitulo">
            Motor 100 % offline · {datos.totalLexicoActivo.toLocaleString("es")}{" "}
            términos activos en memoria
          </p>
        </div>

        <button
          type="button"
          className={
            datos.preferencias.autocorreccionActiva
              ? "glyph-boton glyph-boton-activo"
              : "glyph-boton"
          }
          onClick={() => void manejarAlternarMotor()}
        >
          {datos.preferencias.autocorreccionActiva
            ? "Motor activo"
            : "Motor en pausa"}
        </button>
      </header>

      <nav className="glyph-pestanas" aria-label="Secciones de configuración">
        <button
          type="button"
          className={
            seccion === "apariencia"
              ? "glyph-pestana glyph-pestana-activa"
              : "glyph-pestana"
          }
          onClick={() => setSeccion("apariencia")}
        >
          Apariencia y Temas
        </button>
        <button
          type="button"
          className={
            seccion === "aprendizaje"
              ? "glyph-pestana glyph-pestana-activa"
              : "glyph-pestana"
          }
          onClick={() => setSeccion("aprendizaje")}
        >
          Diccionario y Aprendizaje ({datos.reemplazosAprendidos.length})
        </button>
        <button
          type="button"
          className={
            seccion === "portabilidad"
              ? "glyph-pestana glyph-pestana-activa"
              : "glyph-pestana"
          }
          onClick={() => setSeccion("portabilidad")}
        >
          Importar / Exportar
        </button>
      </nav>

      {mensajeEstado.length > 0 ? (
        <div className="glyph-aviso" role="status">
          {mensajeEstado}
        </div>
      ) : null}

      {seccion === "apariencia" ? (
        <section className="glyph-seccion">
          <div className="glyph-bloque">
            <h2>Vista previa del mini-popup (1 sola sugerencia)</h2>
            <div className="glyph-marco-vista-previa">
              <div className="glyph-superficie glyph-popup">
                <span className="glyph-popup-texto">murciélago</span>
                {temaActual.mostrarIndicadorTab ? (
                  <kbd className="glyph-etiqueta-tab">Tab</kbd>
                ) : null}
              </div>
            </div>
          </div>

          <div className="glyph-bloque">
            <h2>Temas base</h2>
            <div className="glyph-rejilla-temas">
              {temasPredeterminados.map((preset) => (
                <button
                  key={preset.id}
                  type="button"
                  className={
                    temaActual.id === preset.id
                      ? "glyph-tarjeta-tema glyph-tarjeta-seleccionada"
                      : "glyph-tarjeta-tema"
                  }
                  onClick={() => void aplicarCambioTema(preset)}
                >
                  <strong>{preset.nombre}</strong>
                  <span>Material: {preset.materialNativo}</span>
                </button>
              ))}
            </div>
          </div>

          <div className="glyph-bloque glyph-rejilla-controles">
            <label className="glyph-campo">
              <span>Material nativo de ventana</span>
              <select
                value={temaActual.materialNativo}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    nombre: "Personalizado",
                    materialNativo: e.target.value as MaterialNativo,
                  })
                }
              >
                <option value="mica">Mica (Windows 11)</option>
                <option value="acrylic">Acrylic Translúcido (Windows)</option>
                <option value="liquid-glass">
                  Liquid Glass / Vibrancia (macOS)
                </option>
                <option value="solido">Superficie Sólida</option>
              </select>
            </label>

            <label className="glyph-campo">
              <span>Tipografía</span>
              <select
                value={temaActual.familiaTipografica}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    familiaTipografica: e.target.value,
                  })
                }
              >
                {opcionesTipografia.map((op) => (
                  <option key={op.etiqueta} value={op.valor}>
                    {op.etiqueta}
                  </option>
                ))}
              </select>
            </label>

            <label className="glyph-campo">
              <span>Opacidad ({Math.round(temaActual.opacidad * 100)} %)</span>
              <input
                type="range"
                min="0.55"
                max="1"
                step="0.02"
                value={temaActual.opacidad}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    opacidad: Number(e.target.value),
                  })
                }
              />
            </label>

            <label className="glyph-campo">
              <span>Desenfoque / Blur ({temaActual.desenfoquePx} px)</span>
              <input
                type="range"
                min="0"
                max="28"
                step="1"
                value={temaActual.desenfoquePx}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    desenfoquePx: Number(e.target.value),
                  })
                }
              />
            </label>

            <label className="glyph-campo">
              <span>Redondeo de bordes ({temaActual.redondeoPx} px)</span>
              <input
                type="range"
                min="0"
                max="20"
                step="1"
                value={temaActual.redondeoPx}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    redondeoPx: Number(e.target.value),
                  })
                }
              />
            </label>

            <label className="glyph-campo">
              <span>Tamaño de fuente ({temaActual.tamanoFuentePx} px)</span>
              <input
                type="range"
                min="11"
                max="18"
                step="1"
                value={temaActual.tamanoFuentePx}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    tamanoFuentePx: Number(e.target.value),
                  })
                }
              />
            </label>

            <label className="glyph-campo">
              <span>Color de acento</span>
              <input
                type="color"
                value={temaActual.acento}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    acento: e.target.value,
                  })
                }
              />
            </label>

            <label className="glyph-campo glyph-campo-linea">
              <input
                type="checkbox"
                checked={temaActual.mostrarIndicadorTab}
                onChange={(e) =>
                  void aplicarCambioTema({
                    ...temaActual,
                    id: "personalizado",
                    mostrarIndicadorTab: e.target.checked,
                  })
                }
              />
              <span>Mostrar indicador visual de tecla Tab</span>
            </label>
          </div>
        </section>
      ) : null}

      {seccion === "aprendizaje" ? (
        <section className="glyph-seccion">
          <div className="glyph-rejilla-dos-columnas">
            <form
              className="glyph-bloque"
              onSubmit={(e) => void manejarAgregarReemplazo(e)}
            >
              <h2>Añadir par de reemplazo</h2>
              <div className="glyph-fila-inputs">
                <input
                  type="text"
                  placeholder="Error o abreviatura (ej. tmb)"
                  value={origenReemplazo}
                  onChange={(e) => setOrigenReemplazo(e.target.value)}
                />
                <input
                  type="text"
                  placeholder="Corrección (ej. también)"
                  value={destinoReemplazo}
                  onChange={(e) => setDestinoReemplazo(e.target.value)}
                />
                <button type="submit" className="glyph-boton glyph-boton-activo">
                  Guardar
                </button>
              </div>
            </form>

            <form
              className="glyph-bloque"
              onSubmit={(e) => void manejarAgregarPalabra(e)}
            >
              <h2>Añadir al diccionario personal</h2>
              <div className="glyph-fila-inputs">
                <input
                  type="text"
                  placeholder="Nombre, jerga o término propio"
                  value={nuevaPalabra}
                  onChange={(e) => setNuevaPalabra(e.target.value)}
                />
                <button type="submit" className="glyph-boton glyph-boton-activo">
                  Añadir
                </button>
              </div>
            </form>
          </div>

          <div className="glyph-rejilla-dos-columnas">
            <div className="glyph-bloque">
              <h2>
                Reemplazos aprendidos ({datos.reemplazosAprendidos.length})
              </h2>
              <ul className="glyph-lista">
                {datos.reemplazosAprendidos.slice(0, 30).map((item) => (
                  <li
                    key={`${item.palabra_escrita}-${item.palabra_preferida}`}
                  >
                    <span>
                      <code>{item.palabra_escrita}</code> →{" "}
                      <strong>{item.palabra_preferida}</strong>
                    </span>
                    <span className="glyph-contador">{item.frecuencia}×</span>
                  </li>
                ))}
                {datos.reemplazosAprendidos.length === 0 ? (
                  <li className="glyph-vacio">
                    Aún no hay reemplazos registrados. Glyph aprenderá
                    automáticamente cuando deshagas o corrijas una palabra.
                  </li>
                ) : null}
              </ul>
            </div>

            <div className="glyph-bloque">
              <h2>
                Diccionario personal y frecuencias (
                {datos.diccionarioPersonal.length})
              </h2>
              <ul className="glyph-lista">
                {datos.diccionarioPersonal.slice(0, 30).map((item) => (
                  <li key={item.palabra}>
                    <span>{item.palabra}</span>
                    <span className="glyph-contador">{item.frecuencia}×</span>
                  </li>
                ))}
                {datos.diccionarioPersonal.length === 0 ? (
                  <li className="glyph-vacio">
                    Las palabras confirmadas y términos propios aparecerán aquí.
                  </li>
                ) : null}
              </ul>
            </div>
          </div>

          <div className="glyph-bloque">
            <h2>Bigramas frecuentes para sugerencia Tab ({datos.bigramas.length})</h2>
            <ul className="glyph-lista">
              {datos.bigramas.slice(0, 20).map((b) => (
                <li key={`${b.palabra_anterior}-${b.palabra_actual}`}>
                  <span>
                    {b.palabra_anterior} → <strong>{b.palabra_actual}</strong>
                  </span>
                  <span className="glyph-contador">{b.frecuencia}×</span>
                </li>
              ))}
              {datos.bigramas.length === 0 ? (
                <li className="glyph-vacio">
                  Escribe con normalidad para que Glyph aprenda tus secuencias
                  habituales de palabras.
                </li>
              ) : null}
            </ul>
          </div>
        </section>
      ) : null}

      {seccion === "portabilidad" ? (
        <section className="glyph-seccion">
          <div className="glyph-bloque">
            <h2>Modo de importación</h2>
            <label className="glyph-campo glyph-campo-linea">
              <input
                type="checkbox"
                checked={modoFusionar}
                onChange={(e) => setModoFusionar(e.target.checked)}
              />
              <span>
                Fusionar con mi conocimiento actual sumando frecuencias
                (desmarca para reemplazar todo)
              </span>
            </label>
          </div>

          <div className="glyph-rejilla-dos-columnas">
            <div className="glyph-bloque">
              <h2>Paquete rápido JSON / Archivo semilla</h2>
              <p className="glyph-texto-ayuda">
                Exporta tu aprendizaje o carga un archivo semilla local (
                <code>*-seed.json</code>) sin conexión.
              </p>
              <div className="glyph-fila-inputs">
                <button
                  type="button"
                  className="glyph-boton glyph-boton-activo"
                  onClick={() => void manejarDescargarJson()}
                >
                  Descargar paquete .json
                </button>

                <label className="glyph-boton glyph-boton-archivo">
                  Cargar .json o semilla
                  <input
                    type="file"
                    accept=".json,application/json"
                    onChange={(e) => void manejarCargaArchivoJsonLocal(e)}
                    hidden
                  />
                </label>
              </div>
            </div>

            <div className="glyph-bloque">
              <h2>Exportar / Importar por ruta (.json o .sqlite)</h2>
              <form
                className="glyph-fila-inputs"
                onSubmit={(e) => void manejarExportarPorRuta(e)}
              >
                <input
                  type="text"
                  placeholder="Ruta destino (.json o .sqlite)"
                  value={rutaArchivoExportar}
                  onChange={(e) => setRutaArchivoExportar(e.target.value)}
                />
                <button type="submit" className="glyph-boton">
                  Exportar
                </button>
              </form>

              <form
                className="glyph-fila-inputs glyph-margen-superior"
                onSubmit={(e) => void manejarImportarPorRuta(e)}
              >
                <input
                  type="text"
                  placeholder="Ruta origen (.json, *-seed.json o .sqlite)"
                  value={rutaArchivoImportar}
                  onChange={(e) => setRutaArchivoImportar(e.target.value)}
                />
                <button type="submit" className="glyph-boton">
                  Importar
                </button>
              </form>
            </div>
          </div>
        </section>
      ) : null}
    </div>
  );
}
