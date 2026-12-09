// Genera core/tests/fixtures/composition.json ejecutando el código TypeScript ORIGINAL del frontend
// sobre muchas entradas. `cargo test -p streamhive-core` comprueba que el port en Rust da lo mismo.
//   bun core/tests/gen_composition_fixture.ts
// `allowedTrack` vive en media.ts, que importa react y livekit; se extrae su texto para no
// necesitar las dependencias del frontend.
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import * as comp from "../../frontend/src/composition";

const root = resolve(import.meta.dirname, "../..");
const media = readFileSync(resolve(root, "frontend/src/media.ts"), "utf8");
const m = media.match(/export function allowedTrack[\s\S]*?\n}\n/);
if (!m) throw new Error("no se encontró allowedTrack en media.ts");
const js = new Bun.Transpiler({ loader: "ts" }).transformSync(m[0]);
const allowedTrack = new Function(`${js.replace("export ", "")}; return allowedTrack;`)() as (p: any, id: string, s: string) => boolean;

const base = {
  revision: 0, layout: "grid", identities: [] as string[], spotlight: null as string | null, screen: null as string | null,
  screen_audio: false, names: true, logo: null, media_asset: null as string | null, content_mode: "side",
  pip_position: "bottom_right", microphones_enabled: true, background: "#101923", background_asset: null,
  playback: { playing: false, position: 0, started_at_ms: null, volume: 1, looped: false },
};
const inf = (x: number) => (Number.isFinite(x) ? x : null); // JSON no tiene Infinity

const programs: any[] = [];
for (const layout of ["grid", "spotlight", "featured", "screen"])
  for (const content_mode of ["side", "pip", "full"])
    for (const identities of [["a", "b", "c"], []])
      for (const spotlight of [null, "b", "zz"])
        for (const screen of [null, "a"])
          for (const media_asset of [null, "img"])
            for (const screen_audio of [false, true])
              for (const microphones_enabled of [true, false])
                programs.push({ ...base, layout, content_mode, identities, spotlight, screen, media_asset, screen_audio, microphones_enabled });

// Cadenas vacías: en JavaScript son falsas y el original las trata como "sin valor".
for (const layout of ["grid", "spotlight", "featured", "screen"])
  for (const content_mode of ["side", "pip", "full"])
    for (const spotlight of [null, "b", ""])
      for (const screen of [null, "a", ""])
        for (const media_asset of [null, "img", ""])
          for (const screen_audio of [false, true])
            if (spotlight === "" || screen === "" || media_asset === "")
              programs.push({ ...base, layout, content_mode, identities: ["a", "b", "c"], spotlight, screen, media_asset, screen_audio, microphones_enabled: true });

const sources = ["camera", "microphone", "screen_share", "screen_share_audio", "otra"];
// Solo se guardan los campos que varían (el resto son los valores por defecto del programa) y las
// respuestas de `allowed` como una cadena de 0/1 en el orden identidad × fuente.
const ids = ["a", "b", "zz"];
const programCases = programs.map((p) => ({
  layout: p.layout, content_mode: p.content_mode, identities: p.identities, spotlight: p.spotlight, screen: p.screen,
  media_asset: p.media_asset, screen_audio: p.screen_audio, microphones_enabled: p.microphones_enabled,
  visible: comp.visibleIdentities(p as any),
  lead: comp.leadIdentity(p as any),
  allowed: ids.flatMap((id) => sources.map((s) => (allowedTrack(p, id, s) ? "1" : "0"))).join(""),
}));

const playback: any[] = [];
// Las posiciones 1.965–1.975 y 9.965–9.975 caen justo en el borde `duración - 0.03` (duraciones 2 y 10).
for (const position of [0, 2.5, 1.965, 1.97, 1.975, 9.965, 9.97, 9.975])
  for (const started_at_ms of [null, 1000])
    for (const playing of [true, false])
      for (const looped of [true, false])
        for (const now of [0, 1000, 1500, 4000, 14000, 999999])
          for (const duration of [Infinity, 0, 2, 10, 60]) {
            const pb = { playing, position, started_at_ms, volume: 1, looped };
            playback.push({ pb, now, duration: inf(duration), time: comp.playbackTime(pb, now, duration), finished: comp.playbackFinished(pb, now, duration) });
          }

const counts = [0, 1, 2, 3, 4, 5, 6, 7, 8];
const out = {
  camera: ["landscape", "portrait"].flatMap((format) => counts.map((count) => ({ format, count, rects: comp.cameraPositions(count, format as any) }))),
  featured: ["landscape", "portrait"].flatMap((format) => counts.map((count) => ({ format, count, rects: comp.featuredPositions(count, format as any) }))),
  ids, sources, programs: programCases,
  playback,
  assets: ["id", "a b/c?d", "ñ", "a-b_c.d!e~f*g'h(i)", "x&y=z#w", "日本"].flatMap((id) =>
    [undefined, "", "scope", "t k/é"].map((token) => ({ id, token: token ?? null, url: comp.assetUrl(id, token) }))),
  layers: [[575.2, 323.9], [0, 0.2], [1920, 1080], [0.5, 0.5], [100, 100.0001]].map(([w, h]) => ({ w, h, out: comp.layerDimensions({ width: w, height: h }) })),
};
const path = resolve(root, "core/tests/fixtures/composition.json");
writeFileSync(path, JSON.stringify(out));
console.log(`fixture: ${programCases.length} programas, ${playback.length} casos de reproducción -> ${path}`);
