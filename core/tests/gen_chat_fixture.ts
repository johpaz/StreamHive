// Genera core/tests/fixtures/chat.json con el TypeScript ORIGINAL de chat.ts y ArrivalAlert.tsx (arrivals).
//   bun core/tests/gen_chat_fixture.ts
// chat.ts solo usa APIs del navegador dentro de funciones que no se prueban, así que se importa tal cual.
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import * as chat from "../../frontend/src/chat";

const root = resolve(import.meta.dirname, "../..");
const src = readFileSync(resolve(root, "frontend/src/ArrivalAlert.tsx"), "utf8");
const m = src.match(/export function arrivals[\s\S]*?\n}\n/);
if (!m) throw new Error("no se encontró arrivals");
const arrivals = new Function(`${new Bun.Transpiler({ loader: "ts" }).transformSync(m[0]).replace("export ", "")}; return arrivals;`)() as any;

const msg = (id: string, sequence: number, deleted = false, text = "hola") => ({
  id, sequence, conversation_id: "c", sender_id: "p", sender_name: "Ana", sender_role: "guest", text: deleted ? "" : text,
  created_at: 1, client_message_id: id, deleted, attachment: null,
});
// --- mergeMessages: escenarios con solapes, borrados, ids repetidos y empates de secuencia ---
const scenarios = [
  [[msg("b", 2)], [msg("a", 1), msg("b", 2)]],
  [[msg("a", 1, true)], [msg("a", 1)]],
  [[], []],
  [[msg("a", 1), msg("b", 2)], []],
  [[], [msg("b", 2), msg("a", 1)]],
  [[msg("a", 1), msg("a", 5, false, "dup")], [msg("c", 3)]],
  [[msg("x", 1), msg("y", 1), msg("z", 1)], [msg("w", 1)]],
  [[msg("a", 3), msg("b", 1)], [msg("a", 0, false, "nuevo"), msg("c", 1)]],
  [[msg("a", 1, true), msg("b", 2)], [msg("a", 1, false, "revive"), msg("b", 2, true), msg("a", 9, false, "otra")]],
  [[], [msg("a", 1, true), msg("a", 1, false, "tarde")]],
  [[msg("a", -1), msg("b", 0)], [msg("c", -5)]],
].map(([previous, incoming]) => ({ previous, incoming, out: chat.mergeMessages(previous as any, incoming as any) }));

// --- linkParts: casos del test original y bordes ---
const texts = [
  "Mira https://ejemplo.com/guion.pdf, y luego.", "javascript:alert(1) data:text/html,x <b>hola</b>",
  "(https://es.wikipedia.org/wiki/Abeja_(insecto))", "sin enlaces", "", "https://", "http://", "https://a", "xhttps://a.com", "_https://a.com", "-https://a.com",
  "HTTPS://EJEMPLO.COM/Ruta", "Http://A.com/x", "ver http://a.com. fin", "http://a.com/a?b=c&d=e#frag", "http://a.com/x),", "(http://a.com/x)", "((http://a.com/x))",
  "http://a.com/(x)", "http://a.com/(x))", "http://a.com/x)))", "http://a.com/x]", "http://a.com/x}'»", "http://a.com/ñandú", "http://日本.jp/パス", "http://a b",
  "dos http://a.com y https://b.org/z!", "http://a.com\nhttp://b.com", "pegado http://a.com<b>", "http://a.com\"cita\"", "http://exa mple.com", "http://[::1]:8080/x",
  "http://user:pw@host.com/", "http://a.com:99999/", "http://localhost", "http://1.2.3.4/x", "http://a..com", "http://.com", "https://a.com/%zz", "http://a.com/a b",
  "http:///x", "http://:80", "http://a.com otro", "http://a.com\u0085otro", "http://a.com﻿otro", "😀http://a.com😀", "http://a.com/😀", "http://a.com/..", "http://A.COM/./x/../y",
  "https://x.y/a?b=c d", "texto https://x.y.", "http://a.com,http://b.com", "http://a.com;", "http://a.com:", "http://a.com!?", "ftp://a.com http://b.com", "hhttp://a.com", "ahttps://x.com https://y.com",
];
const links = texts.map((text) => ({ text, out: chat.linkParts(text) }));

// --- formatBytes: incluye todos los empates de redondeo ---
const sizes = [0, 1, 900, 1023, 1024, 1535, 1536, 1537, 2048, 2560, 1048575, 1048576, 1048576 + 52428, 1048576 + 52429, 1.25 * 1048576, 1.5 * 1048576, 1.75 * 1048576, 1.05 * 1048576,
  9.95 * 1048576, 9.949 * 1048576, 10 * 1048576 - 1, 10 * 1048576, 10.5 * 1048576, 10.49 * 1048576, 25 * 1048576, 100 * 1048576 + 524288, 1024 ** 3, 5 * 1024 ** 3]
  .map(Math.round);
for (let n = 1048576; n < 1048576 * 12; n += 52429 * 3 + 7) sizes.push(n);
const bytes = sizes.map((n) => ({ n, out: chat.formatBytes(n) }));

const mimes = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/svg+xml", "application/pdf", "", "IMAGE/PNG"].map((mime) => ({ mime, out: chat.isChatImage(mime) }));
const files = [["id", "c"], ["a b/c", "ñ?&"], ["日本", "x#y"], ["a'b(c)!*~", "-_."]].map(([id, conv]) => ({ id, conv, out: chat.chatFileUrl(id, conv) }));
const arr = [[[], []], [["a"], [{ id: "a", name: "Ana" }]], [["a"], [{ id: "a", name: "Ana" }, { id: "g-1", name: "Sara" }]], [[], [{ id: "x", name: "X" }, { id: "y", name: "Y" }]], [["x", "y"], []]]
  .map(([seen, waiting]) => ({ seen, waiting, out: arrivals(new Set(seen as string[]), waiting as any) }));

const path = resolve(root, "core/tests/fixtures/chat.json");
writeFileSync(path, JSON.stringify({ accept: chat.CHAT_FILE_ACCEPT, max: chat.CHAT_FILE_MAX, scenarios, links, bytes, mimes, files, arr }));
console.log(`fixture: ${scenarios.length} mezclas, ${links.length} textos, ${bytes.length} tamaños -> ${path}`);
