# Verificación del explorador 0.1.8

Entorno local Windows 10 x64. La versión instalada de partida era 0.1.7. Antes de cambiar el código pasaron 58 pruebas del núcleo, incluidas las de guardado, detección de cambios externos y recuperación.

| Comprobación automatizada | Resultado |
| --- | --- |
| Núcleo Rust, con archivos temporales reales | 65 aprobadas, incluidas siete nuevas del explorador. |
| TypeScript | 57 aprobadas. El nuevo caso comprueba que el renombrado conserva las ediciones hechas mientras espera al disco. |
| Interfaz con Edge y puente de prueba | 25 aprobadas. Se volvieron a ejecutar los dos casos del explorador tras el ajuste final de cancelación y pasaron. |
| Asociaciones NSIS en registro aislado | 2 aprobadas. |
| Servicios nativos de fuentes y corrección de Windows | 4 aprobadas. |

## Cobertura de la solicitud

1. **MD/TXT y varios niveles**. Los casos Rust recorren una estructura real. Edge comprueba expansión por teclado, filtro, archivo activo y ajuste de ancho.
2. **Abrir, editar y guardar en la ruta**. El núcleo crea un MD, lo abre mediante el explorador y verifica los bytes guardados en esa ruta. La suite previa cubre Guardar como, archivos abiertos por otras vías, cambios externos y recuperación.
3. **Renombrar documento y carpeta abiertos**. La prueba mueve ambos con un borrador y una nota. Comprueba el ID de pestaña, reinicia el gestor y recupera el borrador en la ruta nueva antes de guardarlo.
4. **Crear y duplicar**. Las pruebas verifican la subcarpeta, el documento, la copia por bytes, el rechazo de nombres inválidos o destinos ocupados y que ni un documento nuevo ni una copia hereden una nota de un archivo borrado.
5. **Cambios externos y cierre**. Añadir un archivo aparece al volver a listar. Borrar un archivo fuera del editor desencadena el conflicto de guardado. Cerrar la raíz revoca el acceso del árbol y conserva el documento pendiente.
6. **Escala y autorización**. El núcleo enumera 2.030 archivos, limita la respuesta a 2.000 y verifica la cancelación en la tercera entrada. Otra prueba crea una unión NTFS real y comprueba que listar, abrir, crear, duplicar y renombrar no permiten atravesarla.

Una ejecución inicial de dos pruebas de interfaz agotó el tiempo de espera al hacer clic durante la carga de la página. La ejecución completa en Edge y la comprobación posterior de los dos casos del explorador terminaron correctamente.

## Compilación y comprobación nativa

La compilación optimizada y el empaquetado NSIS terminaron con código de salida 0. El instalador x64 pesa 2,01 MiB. El ejecutable de release declaró el nombre SintaxTrama, versión 0.1.8 y copyright G9C_Studios en sus metadatos.

Se inició directamente el ejecutable en Windows 10 con un Markdown sintético. El árbol de accesibilidad mostró su pestaña, el editor con el texto esperado y el árbol de la carpeta previamente autorizada. El control de ventana no pudo obtener la geometría necesaria para accionar el selector. La validación del selector y las operaciones de Shell (revelar y enviar a la Papelera) siguen pendientes de recorrido manual. La prueba ejecutó el binario de release directamente; la actualización de una instalación real no se ensayó.

## Límites de la verificación

El puente de pruebas Edge simula el selector y los comandos IPC. Las pruebas de archivos usan el motor Rust y NTFS reales. El ensayo de 2.030 entradas comprueba límites y cancelación, pero no mide pausas de interfaz en discos de red ni latencia prolongada. Windows 11 y un equipo limpio siguen pendientes.
