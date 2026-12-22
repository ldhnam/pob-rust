// Checks the built package in Node against the native program: same builds, same JSON.
// `cargo xtask wasm --test` builds everything and runs it.
// Usage: node node.mjs <package folder> <pob program> <repo folder>
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [pkg, pob, root] = process.argv.slice(2).map((p) => resolve(p));
const { initSync, loadGameData, calc, addTimelessTable } = await import(
  pathToFileURL(join(pkg, "pob_wasm.js"))
);

function assert(ok, message) {
  if (!ok) {
    console.error(`FAILED: ${message}`);
    process.exit(1);
  }
}

function thrown(f) {
  try {
    f();
  } catch (e) {
    return String(e);
  }
  return null;
}

// Where two results differ. Numbers are compared at 14 significant digits.
function diff(a, b, path = "") {
  if (typeof a === "number" && typeof b === "number") {
    return a === b || a.toExponential(13) === b.toExponential(13) ? [] : [`${path}: ${a} / ${b}`];
  }
  if (a && b && typeof a === "object" && typeof b === "object") {
    const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
    return [...keys].flatMap((k) => diff(a[k], b[k], `${path}.${k}`));
  }
  return a === b ? [] : [`${path}: ${a} / ${b}`];
}

initSync({ module: readFileSync(join(pkg, "pob_wasm_bg.wasm")) });
assert(thrown(() => calc("x"))?.includes("loadGameData"), "calc without data should throw");
loadGameData(readFileSync(join(pkg, "gamedata.msgpack")));
assert(thrown(() => calc("not a code"))?.includes("share code"), "a bad code should throw");

const builds = [
  "tests/corpus/hand/02-cyclone-melee.xml",
  "tests/corpus/hand/05-raise-zombie-minion.xml",
  "crates/pob-calc/tests/fixtures/builds/66-full-dps-witch.xml",
  "crates/pob-calc/tests/fixtures/builds/76-lethal-pride-marauder.xml",
];
for (const file of builds) {
  const path = join(root, file);
  // Through a share code, as a web page would get it.
  const code = execFileSync(pob, ["encode", path], { encoding: "utf8" });
  const start = performance.now();
  let ours = JSON.parse(calc(code));
  const ms = Math.round(performance.now() - start);
  for (const table of ours.missingTables) {
    const files = table.files.map((f) => readFileSync(join(root, "data/poe1/timeless", f)));
    addTimelessTable(table.jewelType, Buffer.concat(files));
  }
  if (ours.missingTables.length > 0) ours = JSON.parse(calc(code));
  const args = ["--data", join(root, "data/poe1"), "calc", path, "--json"];
  const native = JSON.parse(execFileSync(pob, args, { encoding: "utf8", maxBuffer: 1 << 26 }));
  const different = diff(ours, native);
  assert(different.length === 0, `${file}\n${different.slice(0, 20).join("\n")}`);
  console.log(`ok ${file}: ${Object.keys(ours.player).length} stats, ${ms} ms`);
}
