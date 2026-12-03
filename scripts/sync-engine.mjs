// Add Bleed › Generative (AI, on this computer) runs PDF.dk Desktop's own Tilføj bleed, built as a
// headless page (Desktop: vite.engine.config.ts, src/engine/main.ts). This builds it in Desktop's
// repository and copies the result here – into public/engine (the page and its code) and
// public/pdfjs (pdf.js's character maps and fonts, read from /pdfjs/ as in Desktop) – with
// public/engine/SOURCE.json saying which Desktop commit it is. Run it when Desktop's bleed has
// changed, check the result, and commit the copied files with Flow.
//
//   node scripts/sync-engine.mjs [path to Desktop's repository]   (default: ../pdfdk client)
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const desktop = resolve(process.argv[2] ?? join(here, "..", "pdfdk client"));
if (!existsSync(join(desktop, "vite.engine.config.ts"))) {
  console.error(`No engine in ${desktop} (vite.engine.config.ts is missing).`);
  process.exit(2);
}
const run = (cmd, args) => execFileSync(cmd, args, { cwd: desktop, stdio: ["ignore", "pipe", "inherit"] }).toString().trim();

const commit = run("git", ["rev-parse", "HEAD"]);
const dirty = run("git", ["status", "--porcelain"]).length > 0;
const version = JSON.parse(run("node", ["-p", "JSON.stringify(require('./package.json').version)"]));
console.log(`Building the engine from ${desktop} (${version}, ${commit.slice(0, 7)}${dirty ? " + uncommitted changes" : ""}) …`);
execFileSync("npx", ["vite", "build", "-c", "vite.engine.config.ts"], { cwd: desktop, stdio: "inherit" });

const out = join(here, "public", "engine");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
cpSync(join(desktop, "dist-engine"), out, { recursive: true });
rmSync(join(here, "public", "pdfjs"), { recursive: true, force: true });
cpSync(join(desktop, "public", "pdfjs"), join(here, "public", "pdfjs"), { recursive: true });
writeFileSync(join(out, "SOURCE.json"), JSON.stringify({ desktopVersion: version, commit, uncommittedChanges: dirty, built: new Date().toISOString() }, null, 2) + "\n");
console.log(`Copied to public/engine and public/pdfjs.${dirty ? " NB: Desktop had uncommitted changes – commit them there before shipping this." : ""}`);
