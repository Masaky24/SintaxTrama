# Explorador de archivos y carpetas

En **Archivo → Abrir carpeta…**, elige una carpeta en el selector de Windows. El árbol carga el contenido del nivel visible y deja las subcarpetas cerradas hasta que las expandas. Al seleccionar otra raíz, se reemplaza la vista del árbol. Las pestañas abiertas y sus cambios se conservan. El botón **×** cierra la raíz del árbol. Las carpetas recientes abren el selector en esa ubicación para confirmar el acceso.

- Selecciona un archivo con un clic y ábrelo con doble clic o **Enter**. **Ctrl+S** conserva su ruta y **Ctrl+Mayús+S** abre Guardar como.
- Las **flechas** recorren y expanden el árbol. **Inicio** y **Fin** van a sus extremos. **F2** renombra el elemento seleccionado.
- Arrastra el borde derecho del explorador para cambiar su ancho. También puedes enfocar el separador y ajustar el ancho con flechas.
- Con **↻** se vuelve a leer el disco y se comprueban cambios externos en las pestañas abiertas. **Mostrar otros archivos** revela formatos que aún no se pueden editar.
- **Acciones** ofrece crear documentos o subcarpetas, renombrar, duplicar el archivo guardado en disco y mostrar el elemento en el Explorador de Windows. Los borradores de una pestaña solo entran en la copia si primero los guardas.
- **Enviar a la Papelera** pide confirmación y avisa si una subcarpeta tiene contenido. Windows puede pedir una confirmación adicional si la ubicación no admite Papelera. La carpeta raíz se puede cerrar y revelar.

Si renombras desde el árbol, las pestañas que correspondan siguen abiertas con la ruta nueva. Si otro programa modifica o elimina el archivo, SintaxTrama conserva el borrador y ofrece **Recargar…** o **Guardar copia…**. Si otro programa renombra un archivo, abrir su ruta nueva permite identificar la sesión existente cuando el sistema conserva su identidad física.

## Arquitectura y límites

El componente `FileExplorer` maneja el estado visual del árbol. `Workspace` en TypeScript sigue coordinando todas las pestañas, notas, guardados y checkpoints. El núcleo Rust en `explorer.rs` centraliza los formatos y valida ámbitos y nombres. Las extensiones reservadas para programación todavía se muestran como no editables. Un comando Tauri específico por operación evita un permiso genérico de archivos o de ejecución.

Las lecturas usan un trabajador bloqueante separado de la cola del editor. El trabajador obtiene la ruta autorizada y libera el bloqueo del gestor antes de enumerar. Un contador cancela solicitudes obsoletas entre entradas y la vista descarta respuestas de ramas cerradas o invalidadas. Se inspeccionan hasta 12.000 entradas de un nivel y se devuelven hasta 2.000. La vista limita la caché a 32 directorios, la expansión a 24 y el árbol visible a 4.000 filas. El listado indica cuando es parcial. No hay observador de archivos de fondo.

El selector autorizado guarda raíz y recientes en el almacenamiento local de la aplicación. En Windows, los handles de directorio impiden reemplazar ancestros por enlaces durante las operaciones y se excluyen puntos de reanálisis. Los nombres se validan y la creación, copia y renombrado rechazan destinos ocupados. Tras renombrar, se actualizan rutas por ID y se reescriben las recuperaciones pendientes usando su formato existente. Las escrituras auxiliares pueden fallar después de un cambio de nombre exitoso. El editor mantiene la ruta nueva en memoria y avisa del fallo.

Los documentos nuevos usan el guardado existente. Las copias conservan los bytes y reciben una identidad de notas independiente. Las notas antiguas que aún estén guardadas solo por ruta deben migrarse al abrir el documento antes de renombrar su carpeta. Las notas ya asociadas a un ID persistente conservan su asociación.

Windows gestiona la selección en el Explorador y la Papelera mediante sus APIs de Shell. Ubicaciones de red, nombres que no maneja el Shell y operaciones bloqueadas pueden devolver un error. Los enlaces y uniones quedan fuera del árbol. La raíz elegida se puede quitar del panel sin borrar datos.
