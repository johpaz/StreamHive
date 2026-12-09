# Migración de la UI a GPUI nativo: resultado de la Fase 0

Estado: spike terminado. Solo Linux, una máquina, red por loopback, Chromium como cliente de referencia.

## Qué se probó

| Criterio | Resultado |
|---|---|
| Ventana GPUI nativa | Funciona con GPUI 0.2.2; `xattr` necesita el parche local de `desktop/gpui-app/patches/xattr` |
| Video remoto 720p fluido | 30 fps con el SDK de LiveKit para Rust; 20 fps con el SFU propio (límite de la cámara falsa); ~10 % de un núcleo |
| Publicar cámara | 720p30 a ~2 Mbps, 0 pérdidas; Chromium decodifica el VP8 del codificador Rust |
| Audio | Opus en ambos sentidos; reproducción a 48 kHz sin silencios por falta de datos |

Además: un SFU propio sobre str0m (`sfu-spike/`) con simulcast y selección automática de capa por ancho de banda. Con 10 espectadores a 720p usó ~3 % de un núcleo y ~15 MB.

## Dos rutas de transporte

| | A) SDK de LiveKit para Rust | B) SFU propio con str0m (`sfu-spike/`, `sfu-client/`) |
|---|---|---|
| Dependencias | libwebrtc (C++) | Rust puro de extremo a extremo |
| TURN, reconexión, AEC, supresión de ruido | Los trae | Faltan |
| Compatibilidad con el backend actual (`livekit.rs`, webhooks, Egress) | Total | Habría que reescribirla |
| Riesgo | Bajo | Alto |

**Decisión:** portar la UI con la ruta A. La ruta B queda como línea paralela, sin bloquear nada.

## Sin resolver
- Eco y supresión de ruido en la ruta B.
- Windows y macOS (captura, GPUI, audio): no verificados.
- Compositor nativo y efectos de cámara (Fases 4 y 5 del plan): sin tocar.
- Simulcast publicado desde el cliente nativo: hoy envía una sola capa.
- Pérdida de red real, sesiones largas, TURN y reconexión.
- No se verificó visualmente la imagen en la ventana GPUI (sin herramienta de captura).
- GPUI no tiene versión estable.

## Piezas del spike
- `desktop/gpui-app`: ventana GPUI (`streamhive-gpui`), `lk-camera` y `lk-testpub` (publicadores LiveKit), `native-pub` (publicador nativo).
- `sfu-client`: suscriptor y publicador nativos (str0m, `vp8-decoder`, `vp8-encoder`, `opus-pure`).
- `sfu-spike`: SFU de una sala derivado del ejemplo `chat` de str0m (MIT/Apache-2.0).

Para repetir las pruebas hacen falta el servidor LiveKit de `scripts/install-livekit.mjs` y Chromium de Playwright; los scripts usados no están en el repo.
