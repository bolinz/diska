import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const srcDir = path.join(root, "src");
const distDir = path.join(root, "dist");

fs.rmSync(distDir, { recursive: true, force: true });
fs.mkdirSync(distDir, { recursive: true });

for (const name of ["index.html", "main.js"]) {
  fs.copyFileSync(path.join(srcDir, name), path.join(distDir, name));
}

const stylesSrc = path.join(srcDir, "styles");
const stylesDst = path.join(distDir, "styles");
fs.mkdirSync(stylesDst, { recursive: true });
for (const entry of fs.readdirSync(stylesSrc)) {
  fs.copyFileSync(path.join(stylesSrc, entry), path.join(stylesDst, entry));
}

console.log("Built Diska frontend into dist/");
