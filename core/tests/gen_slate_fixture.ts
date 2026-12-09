// Genera core/tests/fixtures/slate.json ejecutando el código TypeScript ORIGINAL de
// scene-summary.ts, slate.ts, slate-art.ts (color) y useFocusMode.ts (focusAfter).
//   bun core/tests/gen_slate_fixture.ts
// slate-art.ts y useFocusMode.ts importan dependencias del navegador; se extrae el texto de las
// funciones puras para no necesitar las dependencias del frontend.
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import * as summary from "../../frontend/src/scene-summary";
import * as slateMod from "../../frontend/src/slate";

const root = resolve(import.meta.dirname, "../..");
const tr = new Bun.Transpiler({ loader: "ts" });
function extract(file: string, names: string[]) {
  const src = readFileSync(resolve(root, "frontend/src", file), "utf8");
  const chunks = names.map((n) => {
    const m = src.match(new RegExp(`export (?:function|const) ${n}\\b[\\s\\S]*?\\n(?:}|\\S[^\\n]*;)\\n`));
    if (!m) throw new Error(`no se encontró ${n} en ${file}`);
    return m[0].replace("export ", "");
  });
  return new Function(`${tr.transformSync(chunks.join("\n"))}; return {${names.join(",")}};`)() as any;
}
const art = extract("slate-art.ts", ["hexToRgb", "mix", "shiftHue"]);
const focus = extract("useFocusMode.ts", ["focusAfter"]);

const base = {
  revision: 3, layout: "grid", identities: [] as string[], spotlight: null as string | null, screen: null as string | null,
  screen_audio: false, names: true, logo: "logo.png" as string | null, media_asset: null as string | null, content_mode: "side",
  pip_position: "bottom_right", microphones_enabled: true, background: "#101923", background_asset: null as string | null,
  playback: { playing: false, position: 0, started_at_ms: null, volume: 1, looped: false },
};

// --- describeScene ---
const nameMaps = [{ host: "Anfitrión", ana: "Ana" }, { host: "", ana: "Ana" }, {}];
const assetSets = [[], [{ id: "a1", name: "Intro" }], [{ id: "a1", name: "" }]];
const describe: any[] = [];
for (const layout of ["grid", "spotlight", "featured", "screen"])
  for (const identities of [[], ["host"], ["host", "ana"], ["x", "host", "ana", "y"]])
    for (const screen of [null, "ana", "gone", ""])
      for (const media_asset of [null, "a1", "gone", ""])
        for (const [ni, names] of nameMaps.entries())
          for (const [ai, assets] of assetSets.entries()) {
            const program = { ...base, layout, identities, screen, media_asset };
            describe.push({ layout, identities, screen, media_asset, names: ni, assets: ai, out: summary.describeScene(program as any, names, assets as any) });
          }

// --- sameLook: pares que difieren en un solo campo (y ruido que no cuenta) ---
const mutations: [string, any][] = [
  ["layout", "screen"], ["identities", ["a"]], ["identities", ["b", "a"]], ["spotlight", "a"], ["screen", "a"], ["screen_audio", true],
  ["names", false], ["logo", null], ["media_asset", "m"], ["content_mode", "pip"], ["pip_position", "top_left"],
  ["microphones_enabled", false], ["background", "#000000"], ["background_asset", "bg"],
  ["revision", 99], ["playback", { ...base.playback, position: 42, playing: true }],
];
const same = mutations.map(([field, value]) => {
  const a = { ...base, identities: ["a", "b"] };
  const b = { ...a, [field]: value };
  return { field, value, same: summary.sameLook(a as any, b as any) };
});
same.push({ field: "(igual)", value: null, same: summary.sameLook(base as any, { ...base } as any) });

// --- slate.ts ---
const slate = {
  style: "colmena", accent: "#b9ee79", brand_line: "", logo_position: "corner", logo_asset: null as string | null, title: "Volvemos",
  subtitle: "", timer_seconds: 60, timer_label: "", done_label: "", background: "#112233", background_asset: "wall" as string | null,
  show_logo: false, music_asset: null, music_volume: 0.5, auto_on_timer_end: false, show_on_go_live: false,
};
const slateProgram: any[] = [];
for (const show_logo of [true, false])
  for (const logo_position of ["corner", "top"])
    for (const logo_asset of [null, "own.png"])
      for (const programLogo of [null, "logo.png"]) {
        const program = { ...base, layout: "screen", identities: ["host", "ana"], spotlight: "ana", screen: "ana", screen_audio: true, media_asset: "m", logo: programLogo };
        const s = { ...slate, show_logo, logo_position, logo_asset };
        const out = slateMod.slateProgram(program as any, s as any);
        slateProgram.push({ show_logo, logo_position, logo_asset, programLogo, out: { layout: out.layout, identities: out.identities, spotlight: out.spotlight, screen: out.screen, screen_audio: out.screen_audio, media_asset: out.media_asset, microphones_enabled: out.microphones_enabled, names: out.names, background: out.background, background_asset: out.background_asset, logo: out.logo, revision: out.revision } });
      }

const slates = { start: { ...slate, title: "S" }, pause: { ...slate, title: "P" }, end: { ...slate, title: "E" } };
const shown: any[] = [];
for (const hasSlates of [true, false])
  for (const kind of [null, "start", "pause", "end"])
    for (const ends of [null, 5])
      shown.push({ hasSlates, kind, ends, out: (() => { const r = slateMod.shownSlate(hasSlates ? (slates as any) : null, kind ? ({ kind, started_at_ms: 1, ends_at_ms: ends } as any) : null); return r ? { title: r.slate.title, endsAtMs: r.endsAtMs } : null; })() });

const countdown = [0, 1, 59, 60, 65, 3599, 3600, 3725, 86399, 90061, -4, 0.9, 59.99, 1.5, 3600.5].map((s) => ({ s, out: slateMod.formatCountdown(s) }));
const remaining: any[] = [];
for (const ends of [10_000, 0, 1_700_000_000_000])
  for (const now of [0, 5_000, 9_001, 9_999, 10_000, 20_000, ends - 1])
    for (const offset of [0, 2_000, -2_000, 0.5]) remaining.push({ ends, now, offset, out: slateMod.remainingSeconds(ends, now, offset) });
const fitted = ["", "Corto", "x".repeat(60), "ñandú", "😀😀😀", "日本語のテキスト", "x".repeat(25), "x".repeat(26)].flatMap((text) =>
  [6, 1, 150, 0.5].map((base) => ({ text, base, out: slateMod.fittedSize(text, base) })));
// Fondos con casos raros: parseInt acepta prefijos válidos, signos y espacios.
const backgrounds = ["#ffffff", "#101923", "#000000", "#fff", "", "zzzzzz", "#1g2h3i", "#-1-1-1", "#12345", "  ", "#ffff00", "#969696", "#979797", "#969697",
  "#00ff00", "#ff0000", "#0000ff", "#0x0x0x", "# 1 2 3", "#+f+f+f", "#ñññññ", "#F5F8FA", "#10151C", "#ababab", "#999999", "#9a9a9a"];
const ink = backgrounds.map((b) => ({ b, out: slateMod.inkFor(b) }));

// --- color ---
const hexes = ["#ff8000", "roto", "#FF8000", "#fff", "#12345g", "#abcdef", "", "#00000", "#0000000", " #112233", "#112233 "];
const hex = hexes.map((h) => ({ h, out: art.hexToRgb(h) }));
const mixes: any[] = [];
for (const a of [[0, 0, 0], [255, 255, 255], [10, 200, 90]]) for (const b of [[255, 255, 255], [0, 0, 0], [3, 7, 250]]) for (const t of [0, 0.5, 1, 0.25, 0.123, -0.5, 1.5])
  mixes.push({ a, b, t, out: art.mix(a, b, t) });
// Colores pseudoaleatorios deterministas (LCG) además de los clásicos.
let seed = 12345;
const rnd = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff;
const colors: number[][] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [128, 128, 128], [0, 0, 0], [255, 255, 255], [185, 238, 121], [16, 25, 35], [255, 255, 0], [0, 255, 255], [255, 0, 255]];
for (let i = 0; i < 80; i++) colors.push([Math.floor(rnd() * 256), Math.floor(rnd() * 256), Math.floor(rnd() * 256)]);
const hues = colors.flatMap((c) => [0, 30, 90, 120, 180, 240, 300, 360, -90, 45.5, 720].map((d) => ({ c, d, out: art.shiftHue(c, d) })));

// --- focusAfter ---
const focusCases: any[] = [];
for (const current of [true, false]) for (const prev of [null, "a", "b"]) for (const session of [null, "a", "b"]) for (const dismissed of [null, "a", "b"])
  focusCases.push({ current, prev, session, dismissed, out: focus.focusAfter(current, prev, session, dismissed) });

const path = resolve(root, "core/tests/fixtures/slate.json");
writeFileSync(path, JSON.stringify({ describe, same, slateProgram, shown, countdown, remaining, fitted, ink, hex, mixes, hues, focusCases }));
console.log(`fixture: ${describe.length} escenas, ${same.length} pares, ${slateProgram.length} programas de pantalla, ${hues.length} giros de tono -> ${path}`);
