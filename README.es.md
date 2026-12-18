# PickZero

[한국어](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [Español](README.es.md)

> Este documento es un resumen en español. Para el texto completo y la información más reciente, consulta el [README en coreano](README.md); si hay alguna discrepancia, prevalece la versión coreana.

PickZero es una aplicación de escritorio para Windows (Tauri 2 + TypeScript + Rust) que reúne en un solo programa niveles gratuitos, pruebas y una IA local. Clasifica automáticamente el campo de cada pregunta y la envía al proveedor de IA adecuado.

> Cambio de nombre (0.6.4, 2026-12-18): el producto pasó de llamarse FreeAIHub a PickZero para evitar el conflicto con el servicio existente freeaihub.org. Por compatibilidad se mantienen los identificadores internos, como el identifier de Tauri `com.freeaihub.app`, el nombre de servicio de keyring `FreeAIHub` y `freeaihub.db`; cambiarlos podría hacer que los usuarios actuales perdieran sus claves y datos.

## ⚠️ Aviso sobre cargos (léelo, por favor)

- Este programa **no garantiza un uso gratuito.** Tiene una protección de costes que solo deja pasar los modelos de la lista permitida de coincidencia exacta de cada proveedor, pero **una cuenta con un método de pago registrado puede recibir cargos reales si se superan los límites gratuitos o si el proveedor cambia su política.**
- El programa **no puede consultar** el estado de facturación de tu cuenta (si hay un método de pago registrado, el saldo o los límites configurados). Al registrar una clave, solo se guarda si marcas que no tienes método de pago registrado o que has comprobado personalmente los límites de gasto y los avisos de facturación.
- Los dos proveedores condicionales (**Cerebras**, que puede exigir registrar un método de pago, y **custom**, el endpoint que defines tú) no ofrecen garantía de gratuidad, así que quedan fuera del cambio automático y solo pueden usarse en la comparación manual simultánea y en las pruebas de proveedor.
- Los límites gratuitos y las políticas de cada proveedor cambian con frecuencia. Revisa tú mismo las páginas oficiales de precios y límites de cada proveedor y, si puedes, configura en su consola límites de uso y avisos de facturación.

## Funciones principales

- **11 proveedores en un solo lugar**: Gemini, Groq, OpenRouter, Cloudflare, NVIDIA, SambaNova, GLM (Z.ai), Cohere, Cerebras (condicional), Ollama (local) y custom (condicional). Las claves de API de cada proveedor se registran y gestionan desde un único sitio.
- **Clasificación automática en 24 campos**: prompts de imagen y 3D, comprensión de imágenes, corrección de errores, revisión de código, explicación de código, generación de código, diario de desarrollo, artículos de blog, resumen de reuniones y conversaciones, resumen de documentos, consulta de precios y límites, comparación y recomendación, investigación de hechos, tablas y datos, matemáticas y cálculo, traducción, contenido de juegos, diseño de juegos, pulido y corrección, creación e historias, planificación en varios pasos, respuestas cortas rápidas, preguntas de conocimiento y conversación general.
- **Cambio automático**: si el proveedor elegido está bloqueado por límite superado o por un error, se pasa automáticamente al siguiente proveedor candidato (excepto los condicionales).
- **Comparación simultánea**: envía la misma pregunta a varios proveedores y compara las respuestas lado a lado.
- **Respuestas en streaming** y preguntas de seguimiento manteniendo el contexto de la sesión.
- **Protección de costes**: solo permite llamar a modelos de la lista permitida de coincidencia exacta de cada proveedor y bloquea los desvíos hacia modelos de pago (por ejemplo, el abuso de prefijos o de la marca `:free`). Los proveedores con riesgo de cargo automático se señalan en pantalla con insignias y avisos.
- **Detección automática de Ollama local**: detecta el Ollama local en `127.0.0.1:11434` y permite usar los modelos locales instalados. Los modelos en la nube están bloqueados.
- **Custodia de claves**: las claves de API se guardan en el almacén de credenciales del sistema operativo (Windows Credential Manager) y en pantalla solo se muestran los últimos 4 caracteres. El registro de enrutamiento no guarda el texto de las preguntas ni las claves.
- **Modo simulado (mock)**: sin claves de API reales puedes revisar la pantalla, la clasificación por campo, el cambio automático y la comparación con respuestas simuladas (modo desarrollador).
- **Habilidades locales de Agent Skills**: puedes adjuntar un `SKILL.md` local con divulgación progresiva (no se ejecutan scripts).

## Descarga e instalación: estado actual

- **Ahora mismo no hay vía de descarga.** Este repositorio aún no tiene ninguna GitHub Release. La versión actual del código es la **0.6.5** y el instalador NSIS para Windows x64 (`PickZero_0.6.5_x64-setup.exe`) ya está compilado, pero al no haberse publicado la Release no hay forma de descargarlo. Los instaladores de la 0.6.3 y anteriores, con el nombre FreeAIHub, tampoco se publicaron nunca como Release, así que no pueden obtenerse desde este repositorio. Hasta que se publique una Release, hay que compilar desde el código con los pasos siguientes.
- **Cambios en la 0.6.5**: la vista previa de clasificación y enrutamiento aplica ahora el mismo límite de 100.000 caracteres que el envío, y el texto adjunto ya no puede falsificar el delimitador de adjuntos. El borrador de la pregunta de inicio se mantiene al cambiar de pantalla solo durante esta ejecución (sin guardarse en disco), y la pantalla de historial añade búsqueda y exportación a Markdown (solo crea un archivo local).
- El instalador **no está firmado**, por lo que puede aparecer el aviso de Windows SmartScreen. Todavía no hay actualización automática.
- El instalador incluye el modelo y el tokenizador de la tercera capa de clasificación (embeddings de Transformer) junto con onnxruntime. Si el archivo del modelo falta o está dañado, solo se desactiva la tercera capa y se sigue funcionando con la primera y la segunda (palabras clave y similitud con prototipos).
- La instalación y ejecución en un Windows real, las llamadas con claves de API reales y el guardado de claves en la práctica aún no están verificados (sin confirmar).
- Esta versión pública es una instantánea de texto y no incluye binarios como las capturas de pantalla. Las capturas no son de un Windows real, sino una **vista previa simulada** renderizada con Chrome headless a partir del frontend compilado (con datos simulados). Consulta [`app/screenshots/README.md`](app/screenshots/README.md).

## Compilar desde el código

Necesitas Rust (versión estable), Node.js y los [requisitos previos de Tauri 2](https://v2.tauri.app/start/prerequisites/) (en Windows, WebView2 y las herramientas de compilación de MSVC).

```bash
# 1. Regenerar los iconos (imprescindible en la versión pública,
#    que no incluye los binarios de iconos; ejecútalo antes de
#    compilar. Requiere Pillow: pip install Pillow)
python3 app/tools/generate_icon.py

# 2. Compilar el frontend
cd app/src
npm install
npm run build
cd ../..

# 3. Obtener los recursos de embeddings (descarga del modelo, el
#    tokenizador y onnxruntime con comprobación de hash, más las
#    DLL del runtime de VC++; --with-vc es obligatorio)
bash app/tools/fetch_embed_assets.sh --with-vc

# 4. Compilar la aplicación de Windows (instalador NSIS)
cd app
cargo tauri build --bundles nsis
```

- En Linux solo se compila y se prueba el núcleo en Rust (`cargo test`). Cómo obtener o regenerar `prototype_embeddings.bin`, y los pasos y precauciones de la compilación cruzada del instalador de Windows, están en el [README en coreano](README.md) y en [`app/README.md`](app/README.md).
- La única referencia del contrato IPC es [`app/CONTRACT.md`](app/CONTRACT.md).

## En qué se basa la precisión del 96,2 %

La precisión de la clasificación automática por campo se midió con el procedimiento siguiente. Para no inflar las cifras, se incluye también el intento que no alcanzó el listón.

- **Listón**: en preguntas de un conjunto holdout ciego nunca visto, Top1 de al menos el 90 % y Top3 de al menos el 97 %.
- **Holdout10** (82 de 96 preguntas ciegas que pasaron la puerta de similitud tras la congelación): Top1 73/82 (89,0 %) y Top3 78/82 (95,1 %), **por debajo del listón**, así que se degradó a conjunto de desarrollo.
- Después, sin mirar las preguntas de Holdout10, el clasificador se mejoró y se congeló solo con validación cruzada del conjunto degradado, y se juzgó con **Holdout11** (79 de 96 preguntas ciegas que pasaron la puerta): **Top1 76/79 (96,2 %) y Top3 77/79 (97,5 %), por encima del listón**.
- El clasificador tiene tres capas: ① palabras clave y reglas ② similitud con prototipos ③ embeddings de Transformer (`ibm-granite/granite-embedding-97m-multilingual-r2`, Apache-2.0) combinados con una sonda lineal.
- Ojo: con una muestra de 79 preguntas el intervalo de confianza es amplio y la distribución real de preguntas puede diferir. El 96,2 % es el valor medido con ese procedimiento, no una garantía para cualquier pregunta.
- Las preguntas de evaluación y holdout no se incluyen en esta versión pública para preservar el valor de la medición ciega, así que estas cifras no pueden reproducirse desde ella; son el registro medido en el árbol interno que sí contiene las preguntas.

## Contribuir y seguridad

- Cómo contribuir: [`CONTRIBUTING.md`](CONTRIBUTING.md)
- Avisos de seguridad: [`SECURITY.md`](SECURITY.md) (no publiques claves ni datos personales en issues públicos)
- Código de conducta: [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)

## Licencia

El código propio de este proyecto se distribuye con la [licencia MIT](LICENSE).

Los componentes de terceros incluidos o utilizados se rigen por sus propias licencias: el modelo de embeddings y el tokenizador son Apache-2.0 y onnxruntime es MIT; los avisos están en la carpeta `licenses/` de la instalación y en [`app/src-tauri/licenses/MODEL_NOTICE.md`](app/src-tauri/licenses/MODEL_NOTICE.md). El uso de cada proveedor de IA se rige por sus condiciones.
